// DIV Deck Pro firmware - Waveshare ESP32-S3-Touch-LCD-4.3B (800 x 480 IPS, RGB panel, GT911 touch)
// The 15 "keys" are tiles in a 5 x 3 grid over a background: a colour, a picture or an animated
// wallpaper. The DIV Deck app sends the tiles (rendered faces, 133 x 140) and the background; a touch
// on a tile is reported exactly like a key on the MX deck. Same line protocol as the DIV Deck Touch
// (115200, USB CDC), plus the background:
//
//   device -> host
//     HELLO DIVDECK <version> KEYS=15 MODEL=PRO43 ID=<chip> ...  on boot and in reply to "HELLO"
//     D <k> / U <k>                       tile k touched / released (0 = top-left, row-major)
//     PONG, OK, ERR <reason>, NEED/WANT <hash>, SAVED/FAIL <hash>, LOCK <0|1>
//
//   host -> device (as the Touch)
//     HELLO, PING, L, A, P, B, T, G, N, O, IH, IP, IB, IE, K, H, C, R, S
//   new here
//     W c                                 background = the colour from "K"
//     W a <preset>                        animated wallpaper (ondas aurora dunas nebulosa lagoa grafite)
//     W i <hash>                          picture (800 x 480 JPEG). Unknown hash -> "NEED <hash>", the app
//                                         then sends it like a face (IB chunks + IE), any size up to 300 KB
//
// Board (from Waveshare's demo for the 4.3B): RGB565 on 16 pins, 16 MHz, porches 8/8, pulses 4,
// GT911 on I2C 8/9 (INT 4). The CH422G expander keeps its power-on state (backlight on), so it is
// left alone.

#include <Arduino.h>
#include <Wire.h>
#include <LovyanGFX.hpp>
#include <Preferences.h>
#include <esp_ota_ops.h>
#include <esp_partition.h>
#include <LittleFS.h>
#include "mbedtls/base64.h"
#include "esp_lcd_panel_rgb.h"
#include "esp_lcd_panel_ops.h"

#ifndef DIVDECK_VERSION
#define DIVDECK_VERSION "dev"
#endif

static const int SCR_W = 800, SCR_H = 480;
static const uint8_t KEYS = 15, COLS = 5, ROWS = 3;
static const uint32_t HOST_TIMEOUT_MS = 15000;
// Sharing the board with another firmware (partitions_dual.csv: app "giardino"). With no app
// connected, the waiting screen offers a button to it, and the deck goes back to it on its own
// after OTHER_AFTER_MS. The other firmware switches back here when the app says HELLO.
static const uint32_t OTHER_AFTER_MS = 5UL * 60 * 1000;
static const esp_partition_t *otherApp() {
  static const esp_partition_t *p = esp_partition_find_first(ESP_PARTITION_TYPE_APP, ESP_PARTITION_SUBTYPE_ANY, "giardino");
  return p;
}
static void bootOther(bool manual) {
  const esp_partition_t *p = otherApp();
  if (!p) return;
  Preferences d; d.begin("dualboot", false); d.putBool("manual", manual); d.end();   // read by the other side
  if (esp_ota_set_boot_partition(p) == ESP_OK) { Serial.println("SWITCH giardino"); Serial.flush(); delay(50); esp_restart(); }
}
static const int OB_W = 300, OB_H = 46, OB_Y = 362;   // the button on the waiting screen   // generous: macOS can delay a background app's PING by seconds

// RGB panel pins, as the panel's bits: B0..B4, G0..G5, R0..R4
static const int8_t PIN_RGB_BITS[16] = {14, 38, 18, 17, 10, 39, 0, 45, 48, 47, 21, 1, 2, 42, 41, 40};
#define PIN_HSYNC 46
#define PIN_VSYNC  3
#define PIN_DE     5
#define PIN_PCLK   7
#define PIN_SDA    8
#define PIN_SCL    9
#define PCLK_HZ   (16 * 1000 * 1000)   // Waveshare's tested value for this panel
#define PCLK_ACTIVE_NEG 1   // if the picture shimmers or shows a 1-pixel seam, try 0

// The frame buffer is kept in LovyanGFX's sprite format (RGB565 with its two bytes swapped), so
// sprites, faces from the app (big-endian RGB565) and the screen all share one layout. The panel
// still gets the right bits: its data pins are wired to the bus with the two bytes swapped.
static esp_lcd_panel_handle_t panel = nullptr;
// Two frame buffers: everything is drawn into the back one (fb), then present() hands it to the
// panel at the next vsync and brings the new back buffer up to date. Nothing is ever written to
// the buffer being scanned out, so moving wallpapers don't tear.
static uint16_t *fbs[2] = {nullptr, nullptr};
static int frontIx = 0;
static uint16_t *fb = nullptr;              // the back buffer (PSRAM)
static SemaphoreHandle_t vsyncSem = nullptr;
static int dX0 = SCR_W, dY0 = SCR_H, dX1 = 0, dY1 = 0;   // what changed in fb since the last present (fb coords)
// Changes that only the moving wallpaper made: redrawn every frame anyway, so they are not copied
// to the other buffer (that copy was ~1.5 MB of PSRAM traffic per frame and caused glitch lines).
static int cX0 = SCR_W, cY0 = SCR_H, cX1 = 0, cY1 = 0;  // changes that must be copied
static bool animFrame = false;   // set while animStep draws
static bool backStale = false;   // the back buffer is a wallpaper frame behind the screen
static bool hadAnim = false;     // this frame had a wallpaper step
static bool flippedFb();
static inline void markFb(int x0, int y0, int x1, int y1) {
  dX0 = min(dX0, max(0, x0)); dY0 = min(dY0, max(0, y0)); dX1 = max(dX1, min(SCR_W, x1)); dY1 = max(dY1, min(SCR_H, y1));
  if (animFrame) { hadAnim = true; return; }
  if (backStale) {                 // about to draw something else: catch up with the screen first
    memcpy(fb, fbs[frontIx], SCR_W * SCR_H * 2);
    backStale = false;
  }
  cX0 = min(cX0, max(0, x0)); cY0 = min(cY0, max(0, y0)); cX1 = max(cX1, min(SCR_W, x1)); cY1 = max(cY1, min(SCR_H, y1));
}
static void markScreen(int x, int y, int w, int h) {   // screen coordinates (rotation applied)
  if (flippedFb()) markFb(SCR_W - x - w, SCR_H - y - h, SCR_W - x, SCR_H - y);
  else markFb(x, y, x + w, y + h);
}
static bool IRAM_ATTR onVsync(esp_lcd_panel_handle_t, const esp_lcd_rgb_panel_event_data_t *, void *) {
  BaseType_t woke = pdFALSE;
  xSemaphoreGiveFromISR(vsyncSem, &woke);
  return woke == pdTRUE;
}
static LGFX_Sprite scr;                     // draws straight onto fb (lock screen, splash)
static LGFX_Sprite tft;                     // the tiles layer (same size as the screen)
static uint8_t *tileAlpha = nullptr;        // per pixel: 255 tile, 0 background, between = rounded edge
static bool flipped = false;                // rotation: true = turned 180 degrees
static bool flippedFb() { return flipped; }
static void present() {
  if (!panel || dX1 <= dX0 || dY1 <= dY0) return;
  uint16_t *done = fb;
  xSemaphoreTake(vsyncSem, 0);
  esp_lcd_panel_draw_bitmap(panel, 0, 0, SCR_W, SCR_H, done);   // a frame buffer: switches at the next vsync
  xSemaphoreTake(vsyncSem, pdMS_TO_TICKS(80));
  frontIx ^= 1;
  fb = fbs[frontIx ^ 1];
  // bring the new back buffer up to date: everything (it missed wallpaper frames and this frame
  // wasn't one), or only what was drawn besides the wallpaper
  // the next wallpaper step redraws its part of the back buffer anyway; anything else is copied
  backStale = hadAnim;
  hadAnim = false;
  if (cX1 > cX0 && cY1 > cY0) {
    size_t n = (cX1 - cX0) * 2;
    for (int y = cY0; y < cY1; y++) memcpy(fb + y * SCR_W + cX0, done + y * SCR_W + cX0, n);
  }
  scr.setBuffer(fb, SCR_W, SCR_H, 16);
  dX0 = SCR_W; dY0 = SCR_H; dX1 = 0; dY1 = 0;
  cX0 = SCR_W; cY0 = SCR_H; cX1 = 0; cY1 = 0;
}

static bool displayInitHere() {
  esp_lcd_rgb_panel_config_t c = {};
  c.clk_src = LCD_CLK_SRC_DEFAULT;
  c.timings.pclk_hz = PCLK_HZ;
  c.timings.h_res = SCR_W; c.timings.v_res = SCR_H;
  c.timings.hsync_pulse_width = 4; c.timings.hsync_back_porch = 8; c.timings.hsync_front_porch = 8;
  c.timings.vsync_pulse_width = 4; c.timings.vsync_back_porch = 8; c.timings.vsync_front_porch = 8;
  c.timings.flags.pclk_active_neg = PCLK_ACTIVE_NEG;
  c.data_width = 16; c.bits_per_pixel = 16; c.num_fbs = 2;
  c.bounce_buffer_size_px = SCR_W * 10;     // Waveshare's value (20 lines made the picture roll)
  c.dma_burst_size = 64;
  c.hsync_gpio_num = PIN_HSYNC; c.vsync_gpio_num = PIN_VSYNC; c.de_gpio_num = PIN_DE;
  c.pclk_gpio_num = PIN_PCLK; c.disp_gpio_num = -1;
  for (int i = 0; i < 16; i++) c.data_gpio_nums[i] = PIN_RGB_BITS[i ^ 8];   // bytes swapped, see above
  c.flags.fb_in_psram = 1;
  if (esp_lcd_new_rgb_panel(&c, &panel) != ESP_OK) return false;
  esp_lcd_panel_reset(panel);
  esp_lcd_panel_init(panel);
  void *b0 = nullptr, *b1 = nullptr;
  if (esp_lcd_rgb_panel_get_frame_buffer(panel, 2, &b0, &b1) != ESP_OK || !b0 || !b1) return false;
  fbs[0] = (uint16_t *)b0; fbs[1] = (uint16_t *)b1;
  memset(fbs[0], 0, SCR_W * SCR_H * 2); memset(fbs[1], 0, SCR_W * SCR_H * 2);
  frontIx = 0; fb = fbs[1];
  vsyncSem = xSemaphoreCreateBinary();
  esp_lcd_rgb_panel_event_callbacks_t cbs = {};
  cbs.on_vsync = onVsync;
  esp_lcd_rgb_panel_register_event_callbacks(panel, &cbs, nullptr);
  scr.setColorDepth(16);
  scr.setBuffer(fb, SCR_W, SCR_H, 16);
  tft.setColorDepth(16);
  tft.setPsram(true);
  if (!tft.createSprite(SCR_W, SCR_H)) return false;
  tileAlpha = (uint8_t *)ps_calloc(SCR_W * SCR_H, 1);
  return tileAlpha != nullptr;
}

// The panel's interrupt (it refills the bounce buffers from PSRAM ~40 times a frame) runs on the
// core that created the panel. Drawing a frame keeps core 1 busy for tens of ms, which made the
// refills late (lines shifted, the whole picture rolling): the panel is created on core 0.
static volatile int dispOk = -1;
static void dispTask(void *) { dispOk = displayInitHere() ? 1 : 0; vTaskDelete(nullptr); }
static bool displayInit() {
  xTaskCreatePinnedToCore(dispTask, "lcdinit", 6144, nullptr, 10, nullptr, 0);
  while (dispOk < 0) delay(5);
  return dispOk == 1;
}

// GT911 touch controller (address 0x5D or 0x14, decided by the INT pin at its reset)
static uint8_t gtAddr = 0;
static bool gtWrite(uint16_t reg, const uint8_t *d, size_t n) {
  Wire.beginTransmission(gtAddr); Wire.write(reg >> 8); Wire.write(reg & 0xFF);
  for (size_t i = 0; i < n; i++) Wire.write(d[i]);
  return Wire.endTransmission() == 0;
}
static bool gtRead(uint16_t reg, uint8_t *d, size_t n) {
  Wire.beginTransmission(gtAddr); Wire.write(reg >> 8); Wire.write(reg & 0xFF);
  if (Wire.endTransmission(false) != 0) return false;
  if (Wire.requestFrom((int)gtAddr, (int)n) != (int)n) return false;
  for (size_t i = 0; i < n; i++) d[i] = Wire.read();
  return true;
}
static void touchInit() {
  Wire.begin(PIN_SDA, PIN_SCL, 400000);
  for (uint8_t a : {0x5D, 0x14}) {
    Wire.beginTransmission(a);
    if (Wire.endTransmission() == 0) { gtAddr = a; break; }
  }
}
// One touch point in screen coordinates (as the user sees them, rotation applied).
static bool readTouch(int &x, int &y) {
  static bool down = false; static int lx = 0, ly = 0;
  uint8_t st = 0;
  if (gtAddr && gtRead(0x814E, &st, 1) && (st & 0x80)) {   // a new report (otherwise keep the last state)
    uint8_t n = st & 0x0F, p[8];
    down = n > 0 && n <= 5 && gtRead(0x814F, p, 8);
    if (down) { lx = p[1] | (p[2] << 8); ly = p[3] | (p[4] << 8); }
    uint8_t z = 0; gtWrite(0x814E, &z, 1);
  }
  if (down) { x = flipped ? SCR_W - 1 - lx : lx; y = flipped ? SCR_H - 1 - ly : ly; }
  return down;
}

static Preferences prefs;
struct Tile {
  uint32_t color;
  char label[24];
  char kind[8];      // txt play next prev volup voldown mute none
  char text[16];
  char icon[12];     // icon hash ("" = none): file /i/<hash>
};
// Tile faces: the app renders each whole tile (icon, text, anti-aliased) as a 140 x 130 RGB565
// (big-endian) picture, cached in flash by hash; the rounded corners are cut here, over the
// background. Without one the deck draws its own.
static const int FACE_W = 140, FACE_H = 130, FACE_R = 22;   // must match the app (FACE_L_*)
static const size_t ICON_BYTES = FACE_W * FACE_H * 2;
static bool haveFace[KEYS];
static uint16_t faceBuf[FACE_W * FACE_H];
static const size_t STAGE_MAX = 300 * 1024;       // a face, or a wallpaper JPEG
static uint8_t *stage = nullptr;                  // what is being received (PSRAM)
static size_t stageLen = 0;
static char stageHash[12] = "";
static bool fsOk = false;
static Tile tiles[KEYS];
static bool tileDirty[KEYS];
static char profileName[32] = "";
static uint32_t pressColor = 0xFFFFFF;
static uint32_t bgColor = 0x000000;
static bool fullRedraw = false;   // behind the tiles and the status bar (per profile, from the app: "K rrggbb")
static uint8_t brightness = 48, rotation = 0;   // 0 upright, 2 turned 180 degrees
static uint32_t lastPing = 0;
static bool wasStandalone = true;
static int8_t touched = -1;
static bool locked = false;
static bool waiting = true;        // no app connected: the grid is hidden behind the "open the app" screen
static bool hostSeen = false;      // got a HELLO/PING since boot
static inline bool covered() { return locked || waiting; }       // swipe down from the top edge: screen locked, logo animation
static uint32_t lockFrame = 0;
// status bar (like a phone): time, profile, date. The app sends the local time and what to show.
static uint8_t hdrMask = 0x0F;     // bit0 bar on, bit1 time, bit2 date, bit3 profile
static int64_t clockBase = 0;      // local time (s since epoch) at clockAt
static uint32_t clockAt = 0;
static int lastMinute = -1;

// ---------------------------------------------------------------- persistence
static uint8_t wallModeSaved = 0;
static char wallPresetSaved[12] = "ondas", wallHashSaved[12] = "";
static uint8_t wallModeNow();
static const char *wallPresetNow();
static const char *wallHashNow();
static void loadSettings() {
  prefs.begin("divpro43", true);
  brightness = prefs.getUChar("bri", 48);
  rotation = prefs.getUChar("rot", 0);
  hdrMask = prefs.getUChar("hdr", 0x0F);
  pressColor = prefs.getUInt("press", 0xFFFFFF);
  bgColor = prefs.getUInt("bg", 0x000000);
  prefs.getString("name", profileName, sizeof profileName);
  wallModeSaved = prefs.getUChar("wm", 0);
  prefs.getString("wp", wallPresetSaved, sizeof wallPresetSaved);
  prefs.getString("wh", wallHashSaved, sizeof wallHashSaved);
  bool have = prefs.getBytesLength("tiles2") == sizeof tiles;
  if (have) prefs.getBytes("tiles2", tiles, sizeof tiles);
  prefs.end();
  if (!have) {
    static const char *demo[KEYS] = {"VS Code", "Figma", "Claude", "Discord", "Steam", "Print", "Mudo", "Notas",
                                     "Terminal", "Spotify", "Play", "Anterior", "Proxima", "Vol -", "Vol +"};
    static const uint32_t pal[] = {0x0a84ff, 0x30d158, 0xff9f0a, 0xbf5af2, 0x38d6ff};
    for (uint8_t k = 0; k < KEYS; k++) {
      tiles[k].color = pal[k % 5];
      strlcpy(tiles[k].label, demo[k], sizeof tiles[k].label);
      strlcpy(tiles[k].kind, "txt", sizeof tiles[k].kind);
      strlcpy(tiles[k].text, String(demo[k]).substring(0, 2).c_str(), sizeof tiles[k].text);
    }
    for (uint8_t k = 0; k < KEYS; k++) tiles[k].icon[0] = '\0';
    const char *media[] = {"play", "prev", "next", "voldown", "volup"};
    for (uint8_t i = 0; i < 5; i++) strlcpy(tiles[10 + i].kind, media[i], sizeof tiles[0].kind);
  }
}

static void saveSettings() {
  prefs.begin("divpro43", false);
  prefs.putUChar("bri", brightness);
  prefs.putUChar("rot", rotation);
  prefs.putUChar("hdr", hdrMask);
  prefs.putUInt("press", pressColor);
  prefs.putUInt("bg", bgColor);
  prefs.putString("name", profileName);
  prefs.putUChar("wm", wallModeNow());
  prefs.putString("wp", wallPresetNow());
  prefs.putString("wh", wallHashNow());
  prefs.putBytes("tiles2", tiles, sizeof tiles);
  prefs.end();
}
// Flash writes pause the panel's refill interrupt (a visible glitch); a profile change sets several
// values at once, so they are written together a moment later.
static uint32_t saveAt = 0;
static void saveSoon() { saveAt = millis() | 1; }

// ---------------------------------------------------------------- icons (flash cache by hash)
// The list of cached faces lives in RAM (built once at boot), so checking or making room for a
// face never walks the flash. Full cache: the face used longest ago goes first, never one on screen.
// Background prefetch ("IP") only fills free room or replaces faces the app no longer offers:
// it can't push out faces that profiles still use, so switching profiles never waits for a transfer.
static String iconPath(const char *hash) { return String("/i/") + hash; }

struct CacheEntry { char hash[12]; uint32_t used; };
static const int CACHE_MAX = 400;
static CacheEntry cache[CACHE_MAX];
static int cacheCount = 0, cacheCap = 0;
static uint32_t useClock = 1, offerMark = 0;   // offerMark: faces not used/offered since the app's HELLO are stale
static int wantsOut = 0;                        // prefetch faces asked for and not received yet

static int cacheFind(const char *h) {
  if (!h || !h[0]) return -1;
  for (int i = 0; i < cacheCount; i++) if (!strcmp(cache[i].hash, h)) return i;
  return -1;
}
static void cacheTouch(const char *h) { int i = cacheFind(h); if (i >= 0) cache[i].used = ++useClock; }
static bool onScreen(const char *h) { for (uint8_t k = 0; k < KEYS; k++) if (!strcmp(tiles[k].icon, h)) return true; return false; }
static void cacheDrop(int i) {
  LittleFS.remove(iconPath(cache[i].hash));
  cache[i] = cache[--cacheCount];
}
// Free one slot. needed = the face is on screen now (may push out any face not on screen);
// otherwise only stale ones (not used or offered since the app connected) may go.
static bool cacheEvict(bool needed) {
  int pick = -1;
  for (int i = 0; i < cacheCount; i++) {
    if (onScreen(cache[i].hash)) continue;
    if (!needed && cache[i].used > offerMark) continue;
    if (pick < 0 || cache[i].used < cache[pick].used) pick = i;
  }
  if (pick < 0) return false;
  cacheDrop(pick);
  return true;
}

static void cacheInit() {
  cacheCount = 0;
  // every face takes 4 blocks of 4 KB. LittleFS needs real slack for its directory records and
  // copy-on-write: run it close to full and every write turns slow (and can fail), so keep ~12% free.
  size_t blocks = (ICON_BYTES + 4095) / 4096, total = LittleFS.totalBytes() / 4096;
  cacheCap = min<int>(CACHE_MAX, (total - total / 8) / blocks);
  File dir = LittleFS.open("/i");
  if (!dir) return;
  for (File f = dir.openNextFile(); f; f = dir.openNextFile()) {
    String n = f.name();
    bool ok = f.size() == ICON_BYTES && n.length() < sizeof cache[0].hash && cacheCount < CACHE_MAX;
    time_t t = f.getLastWrite();
    f.close();
    if (!ok) { LittleFS.remove(String("/i/") + n); continue; }   // partial file (or far too many)
    strlcpy(cache[cacheCount].hash, n.c_str(), sizeof cache[0].hash);
    cache[cacheCount].used = (uint32_t)t;   // turned into a 1..n order below
    cacheCount++;
  }
  dir.close();
  // oldest write = least recently used
  for (int i = 1; i < cacheCount; i++)
    for (int j = i; j > 0 && cache[j].used < cache[j - 1].used; j--) { CacheEntry x = cache[j]; cache[j] = cache[j - 1]; cache[j - 1] = x; }
  while (cacheCount > cacheCap) {   // more than fits with slack (older firmware filled it up): drop the oldest
    LittleFS.remove(iconPath(cache[0].hash));
    memmove(cache, cache + 1, (--cacheCount) * sizeof cache[0]);
  }
  for (int i = 0; i < cacheCount; i++) cache[i].used = ++useClock;
}

// Store a received face. Returns false if there was no room it was allowed to make.
static bool cacheStore(const char *h, const uint8_t *data) {
  if (!fsOk) return false;
  int i = cacheFind(h);
  if (i < 0) {
    bool needed = onScreen(h);
    while (cacheCount >= cacheCap) if (!cacheEvict(needed)) return false;
  }
  for (int attempt = 0; attempt < 2; attempt++) {
    File f = LittleFS.open(iconPath(h), "w");
    size_t n = f ? f.write(data, ICON_BYTES) : 0;
    if (f) f.close();
    if (n == ICON_BYTES) {
      if (i < 0) { strlcpy(cache[cacheCount].hash, h, sizeof cache[0].hash); i = cacheCount++; }
      cache[i].used = ++useClock;
      return true;
    }
    LittleFS.remove(iconPath(h));   // flash fuller than counted: make one more slot and retry
    if (i >= 0) { cache[i] = cache[--cacheCount]; i = -1; }
    if (cacheCount > 0) cacheCap = min(cacheCap, cacheCount);
    if (!cacheEvict(onScreen(h))) return false;
  }
  return false;
}

static bool loadIcon(uint8_t k) {
  haveFace[k] = fsOk && cacheFind(tiles[k].icon) >= 0;
  if (haveFace[k]) cacheTouch(tiles[k].icon);
  return haveFace[k];
}

// Faces drawn recently also stay in PSRAM, so switching between the usual profiles doesn't
// read 15 files from flash every time.
struct RamFace { char hash[12]; uint32_t used; uint8_t *px; };
static const int RAM_MAX = 110;
static RamFace ramFaces[RAM_MAX];
static int ramCount = 0, ramCap = 0;
static uint32_t ramClock = 0;

static void ramInit() {
  if (!psramFound()) return;
  long room = (long)ESP.getFreePsram() - 1024 * 1024;   // leave some for everything else
  ramCap = constrain(room / (long)ICON_BYTES, 0L, (long)RAM_MAX);
}
static uint8_t *ramGet(const char *h) {
  for (int i = 0; i < ramCount; i++) if (!strcmp(ramFaces[i].hash, h)) { ramFaces[i].used = ++ramClock; return ramFaces[i].px; }
  return nullptr;
}
static void ramPut(const char *h, const uint8_t *px) {
  if (!ramCap || !h[0]) return;
  uint8_t *dst = ramGet(h);
  if (!dst) {
    int i;
    if (ramCount < ramCap) {
      dst = (uint8_t *)ps_malloc(ICON_BYTES);
      if (!dst) { ramCap = ramCount; if (!ramCount) return; }
    }
    if (dst) i = ramCount++;
    else {   // full: reuse the least recently drawn
      i = 0;
      for (int j = 1; j < ramCount; j++) if (ramFaces[j].used < ramFaces[i].used) i = j;
      dst = ramFaces[i].px;
    }
    strlcpy(ramFaces[i].hash, h, sizeof ramFaces[i].hash);
    ramFaces[i].px = dst; ramFaces[i].used = ++ramClock;
  }
  memcpy(dst, px, ICON_BYTES);
}


static bool drawFace(uint8_t k, int x, int y) {   // into the tiles layer
  const uint8_t *px = ramGet(tiles[k].icon);
  if (!px) {
    File f = LittleFS.open(iconPath(tiles[k].icon), "r");
    if (!f) return false;
    bool ok = f.read((uint8_t *)faceBuf, ICON_BYTES) == ICON_BYTES;
    f.close();
    if (!ok) return false;
    ramPut(tiles[k].icon, (const uint8_t *)faceBuf);
    px = (const uint8_t *)faceBuf;
  }
  tft.pushImage(x, y, FACE_W, FACE_H, (const lgfx::swap565_t *)px);
  return true;
}

// ---------------------------------------------------------------- layout
// 5 x 3 tiles of 133 x 140 with 12 px gaps, centred; the status bar sits above them.
// 800 x 480: a 48 px status bar, then 5 x 3 tiles of 140 x 130 with 14 px gaps, 22 px margins.
static const int GAP = 14, HDR_H = 48;
static const int GRID_W = COLS * FACE_W + (COLS - 1) * GAP, GRID_H = ROWS * FACE_H + (ROWS - 1) * GAP;
static const int MARGIN = (SCR_W - GRID_W) / 2;
static bool hdrOn() { return hdrMask & 1; }
static int tileW() { return FACE_W; }
static int tileH() { return FACE_H; }
static int gridTop() { return hdrOn() ? HDR_H : (SCR_H - GRID_H) / 2; }
static int tileX(uint8_t k) { return MARGIN + (k % COLS) * (FACE_W + GAP); }
static int tileY(uint8_t k) { return gridTop() + (k / COLS) * (FACE_H + GAP); }

static uint16_t rgb(uint32_t c, float f = 1.0f) {
  uint8_t r = ((c >> 16) & 0xFF) * f, g = ((c >> 8) & 0xFF) * f, b = (c & 0xFF) * f;
  return tft.color565(r, g, b);
}
static bool isLight(uint32_t c, float f) {
  float r = ((c >> 16) & 0xFF) * f, g = ((c >> 8) & 0xFF) * f, b = (c & 0xFF) * f;
  return 0.299f * r + 0.587f * g + 0.114f * b > 165;
}
static inline uint16_t sw(uint16_t v) { return (v >> 8) | (v << 8); }   // RGB565 <-> the buffers' byte order

// ---------------------------------------------------------------- background
// Colour, picture or animated wallpaper. Everything not covered by a tile shows it; tile corners
// and empty slots are blended over it.
enum WallMode : uint8_t { WALL_COLOR = 0, WALL_IMAGE = 1, WALL_ANIM = 2 };
static WallMode wallMode = WALL_COLOR;
static char wallHash[12] = "";              // picture shown / wanted
static char wallPreset[12] = "ondas";
static uint16_t *wallPic = nullptr;         // decoded picture, 800 x 480, buffer byte order
static LGFX_Sprite wallSprite;
static bool bgLight();
static uint8_t wallModeNow() { return wallMode; }
static const char *wallPresetNow() { return wallPreset; }
static const char *wallHashNow() { return wallHash; }

// Animated wallpapers: the app's recipes (wallpapers.ts), drawn per pixel at 160 x 96 and
// stretched with bilinear filtering and dithering when composed.
struct WallPreset { const char *id; uint8_t algo; uint32_t base[2]; uint32_t col[4]; float speed; };
static const WallPreset PRESETS[] = {
  {"ondas",    0, {0x07112b, 0x0d2350}, {0x1f6fff, 0x3ec7ff, 0x8b5cff, 0xff5fa8}, 5.0f},
  {"aurora",   1, {0x050a14, 0x0a1424}, {0x19e6a1, 0x1fa2ff, 0x7b5cff, 0x2bd4ff}, 4.0f},
  {"dunas",    2, {0xffb86b, 0xff7a59}, {0xe0605a, 0xb8465f, 0x7e3560, 0x3e2449}, 3.0f},
  {"nebulosa", 1, {0x0b0614, 0x140a22}, {0xb14dff, 0xff4f9a, 0x4f5bff, 0xff8a3d}, 4.0f},
  {"lagoa",    2, {0x9fe7ff, 0x4fb8e8}, {0x2f9bd1, 0x1c78b0, 0x13558a, 0x0a345c}, 2.5f},
  {"grafite",  0, {0x0e0f12, 0x1a1c21}, {0x3a3d45, 0x5a5e69, 0x8b909c, 0xc7cbd4}, 3.5f},
};
static const WallPreset &presetById(const char *id) {
  for (auto &p : PRESETS) if (!strcmp(p.id, id)) return p;
  return PRESETS[0];
}
static const int LW = 160, LH = 96;
static const float WALL_T = 20.0f;   // the moment of the preset's motion shown (same as the app's preview)
static uint8_t *low = nullptr;   // LW x LH x RGB
static inline float ch(uint32_t c, int s) { return ((c >> s) & 0xFF) / 255.0f; }

static void renderLow(const WallPreset &p, float t) {
  static const float TAU = 6.2831853f;
  static float cy[4][LW], cy2[4][LW];
  float w = LW, h = LH;
  // per column: the curves of each ribbon / hill
  for (int i = 0; i < 4; i++) {
    if (p.algo == 0) {
      float ph = t * TAU * p.speed / 60 * (1 + i * 0.23f) + i * 1.7f;
      float y0 = h * (0.28f + i * 0.15f), amp = h * (0.10f + 0.03f * sinf(ph * 0.7f)), thick = h * (0.20f + 0.06f * sinf(ph * 0.5f + i));
      for (int x = 0; x < LW; x++) {
        float u = x / w * TAU;
        cy[i][x] = y0 + amp * sinf(u * 0.9f + ph) + amp * 0.45f * sinf(u * 2.1f - ph * 1.3f + i);
        cy2[i][x] = y0 + thick + amp * sinf(u * 0.9f + ph + 0.6f) + amp * 0.35f * sinf(u * 1.7f - ph + i);
      }
    } else if (p.algo == 2) {
      float ph = t * TAU * p.speed / 60 * (0.4f + i * 0.35f) + i * 1.3f;
      float y0 = h * (0.42f + i * 0.13f), amp = h * (0.07f + i * 0.012f);
      for (int x = 0; x < LW; x++) {
        float u = x / w * TAU;
        cy[i][x] = y0 + amp * sinf(u * (0.8f + i * 0.25f) + ph) + amp * 0.5f * sinf(u * (1.9f + i * 0.3f) - ph * 0.6f);
        cy2[i][x] = y0 - amp;   // top of this hill's gradient
      }
    }
  }
  float gx[4], gy[4], gr[4];
  if (p.algo == 1) for (int i = 0; i < 4; i++) {
    float ph = t * TAU * p.speed / 60 + i * 2.1f;
    gx[i] = w * (0.5f + 0.38f * sinf(ph * (0.7f + i * 0.13f) + i));
    gy[i] = h * (0.5f + 0.34f * cosf(ph * (0.9f - i * 0.11f) + i * 0.6f));
    gr[i] = w * (0.42f + 0.08f * sinf(ph * 1.3f + i));
  }
  uint8_t *o = low;
  for (int y = 0; y < LH; y++) {
    float v = y / (h - 1);
    float r0 = ch(p.base[0], 16) + (ch(p.base[1], 16) - ch(p.base[0], 16)) * v;
    float g0 = ch(p.base[0], 8) + (ch(p.base[1], 8) - ch(p.base[0], 8)) * v;
    float b0 = ch(p.base[0], 0) + (ch(p.base[1], 0) - ch(p.base[0], 0)) * v;
    for (int x = 0; x < LW; x++) {
      float r = r0, g = g0, b = b0;
      if (p.algo == 0) {            // ribbons, "screen" blended
        for (int i = 0; i < 4; i++) {
          float top = cy[i][x], bot = cy2[i][x];
          float cov = constrain(y + 0.5f - top, 0.f, 1.f) * constrain(bot - (y - 0.5f), 0.f, 1.f);   // soft edges
          if (cov <= 0) continue;
          float amp = h * 0.13f, a0 = top - amp, a1 = bot + amp, f = (y - a0) / (a1 - a0);
          float a = (f < 0.45f ? f / 0.45f * 0.55f : (1 - f) / 0.55f * 0.55f) * cov;
          uint32_t c = p.col[i];
          r = 1 - (1 - r) * (1 - ch(c, 16) * a); g = 1 - (1 - g) * (1 - ch(c, 8) * a); b = 1 - (1 - b) * (1 - ch(c, 0) * a);
        }
      } else if (p.algo == 1) {     // soft lights, added, then a vignette
        for (int i = 0; i < 4; i++) {
          float dx = x - gx[i], dy = y - gy[i], d = sqrtf(dx * dx + dy * dy) / gr[i];
          if (d >= 1) continue;
          float a = d < 0.5f ? 0.55f - 0.74f * d : 0.36f * (1 - d);
          uint32_t c = p.col[i];
          r += ch(c, 16) * a; g += ch(c, 8) * a; b += ch(c, 0) * a;
        }
        float dx = x - w / 2, dy = y - h / 2, d = sqrtf(dx * dx + dy * dy), d0 = h * 0.3f, d1 = w * 0.75f;
        float vg = d <= d0 ? 0 : (d >= d1 ? 0.45f : 0.45f * (d - d0) / (d1 - d0));
        r *= 1 - vg; g *= 1 - vg; b *= 1 - vg;
      } else {                      // hills, back to front
        for (int i = 0; i < 4; i++) {
          float cov = constrain(y + 0.5f - cy[i][x], 0.f, 1.f);   // soft ridge
          if (cov <= 0) continue;
          uint32_t c = p.col[i];
          float f = (y - cy2[i][x]) / (h - cy2[i][x]);
          float k = i == 3 ? 1 - f : 1;   // the front hill fades to black at the bottom
          r += (ch(c, 16) * k - r) * cov; g += (ch(c, 8) * k - g) * cov; b += (ch(c, 0) * k - b) * cov;
        }
      }
      *o++ = (uint8_t)(constrain(r, 0.f, 1.f) * 255); *o++ = (uint8_t)(constrain(g, 0.f, 1.f) * 255); *o++ = (uint8_t)(constrain(b, 0.f, 1.f) * 255);
    }
  }
}

static const uint8_t BAYER[16] = {0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5};
static inline uint16_t pack(int r, int g, int b, int x, int y) {   // 8-bit RGB -> RGB565 (dithered), buffer order
  int d = BAYER[(y & 3) * 4 + (x & 3)];
  r = min(255, r + (d >> 1)); g = min(255, g + (d >> 2)); b = min(255, b + (d >> 1));
  return sw(((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3));
}
// background pixel at (x, y), buffer byte order
static inline uint16_t bgAt(int x, int y) {
  if (wallMode == WALL_IMAGE && wallPic) return wallPic[y * SCR_W + x];
  if (wallMode == WALL_ANIM && low) {
    int fx = x * ((LW - 1) << 8) / (SCR_W - 1), fy = y * ((LH - 1) << 8) / (SCR_H - 1);
    int x0 = fx >> 8, y0 = fy >> 8, ax = fx & 255, ay = fy & 255;
    int x1 = min(x0 + 1, LW - 1), y1 = min(y0 + 1, LH - 1);
    const uint8_t *p00 = low + (y0 * LW + x0) * 3, *p01 = low + (y0 * LW + x1) * 3, *p10 = low + (y1 * LW + x0) * 3, *p11 = low + (y1 * LW + x1) * 3;
    int c[3];
    for (int i = 0; i < 3; i++) {
      int t = p00[i] * (256 - ax) + p01[i] * ax, u = p10[i] * (256 - ax) + p11[i] * ax;
      c[i] = (t * (256 - ay) + u * ay) >> 16;
    }
    return pack(c[0], c[1], c[2], x, y);
  }
  uint16_t v = sw(tft.color565((bgColor >> 16) & 0xFF, (bgColor >> 8) & 0xFF, bgColor & 0xFF));
  return v;
}
static inline uint16_t blend(uint16_t fgS, uint16_t bgS, uint8_t a) {   // both in buffer order
  uint16_t f = sw(fgS), b = sw(bgS);
  int r = ((f >> 11) * a + (b >> 11) * (255 - a)) / 255;
  int g = (((f >> 5) & 63) * a + ((b >> 5) & 63) * (255 - a)) / 255;
  int bl = ((f & 31) * a + (b & 31) * (255 - a)) / 255;
  return sw((r << 11) | (g << 5) | bl);
}
static inline void fbPut(int x, int y, uint16_t v) {
  if (flipped) fb[(SCR_H - 1 - y) * SCR_W + (SCR_W - 1 - x)] = v; else fb[y * SCR_W + x] = v;
}

// ---------------------------------------------------------------- tile mask
// Rounded-rectangle coverage of every tile (anti-aliased corners); empty slots are a faint glass.
static const uint8_t EMPTY_ALPHA = 34;
static bool tileEmpty(uint8_t k) { return !strcmp(tiles[k].kind, "none") && !tiles[k].label[0] && !haveFace[k]; }
static uint8_t roundCov(int px, int py, int w, int h, int r) {   // 0..255 coverage of pixel centre
  float cx = px + 0.5f, cy = py + 0.5f, dx = 0, dy = 0;
  if (cx < r) dx = r - cx; else if (cx > w - r) dx = cx - (w - r);
  if (cy < r) dy = r - cy; else if (cy > h - r) dy = cy - (h - r);
  if (dx == 0 || dy == 0) return 255;
  float d = sqrtf(dx * dx + dy * dy), c = r + 0.5f - d;
  return c >= 1 ? 255 : (c <= 0 ? 0 : (uint8_t)(c * 255));
}
static void maskTile(uint8_t k) {
  int x0 = tileX(k), y0 = tileY(k);
  uint8_t scale = tileEmpty(k) ? EMPTY_ALPHA : 255;
  for (int y = 0; y < FACE_H; y++) {
    uint8_t *row = tileAlpha + (y0 + y) * SCR_W + x0;
    for (int x = 0; x < FACE_W; x++) row[x] = (uint16_t)roundCov(x, y, FACE_W, FACE_H, FACE_R) * scale / 255;
  }
}
static void buildMask() {
  memset(tileAlpha, 0, SCR_W * SCR_H);
  for (uint8_t k = 0; k < KEYS; k++) maskTile(k);
}

// Compose rows y0..y1 (tiles layer over the background) into the frame buffer. onlyBg: skip pixels
// fully covered by a tile (they don't change when only the background moves).
static void composeRect(int x0, int y0, int w, int h, bool onlyBg = false) {
  x0 = max(0, x0); y0 = max(0, y0);
  int x1 = min(SCR_W, x0 + w), y1 = min(SCR_H, y0 + h);
  markScreen(x0, y0, x1 - x0, y1 - y0);
  const uint16_t *lay = (const uint16_t *)tft.getBuffer();
  for (int y = y0; y < y1; y++) {
    const uint8_t *al = tileAlpha + y * SCR_W;
    const uint16_t *ly = lay + y * SCR_W;
    for (int x = x0; x < x1; x++) {
      uint8_t a = al[x];
      if (a == 255) { if (!onlyBg) fbPut(x, y, ly[x]); continue; }
      uint16_t b = bgAt(x, y);
      fbPut(x, y, a ? blend(ly[x], b, a) : b);
    }
  }
}

static uint16_t bg565() { return tft.color565((bgColor >> 16) & 0xFF, (bgColor >> 8) & 0xFF, bgColor & 0xFF); }
static bool bgLight() {
  if (wallMode == WALL_ANIM) { uint32_t b = presetById(wallPreset).base[1]; return isLight(b, 1.0f); }
  if (wallMode == WALL_IMAGE) return false;   // pictures: light text with a shadow reads best
  return isLight(bgColor, 1.0f);
}

// ---------------------------------------------------------------- tiles
static void drawSpeaker(int cx, int cy, uint16_t col) {
  tft.fillRect(cx - 24, cy - 9, 11, 18, col);
  tft.fillTriangle(cx - 15, cy, cx - 1, cy - 18, cx - 1, cy + 18, col);
}

static void drawGlyph(const Tile &t, int cx, int cy, int w, uint16_t fg) {
  if (!strcmp(t.kind, "play")) {
    tft.fillTriangle(cx - 12, cy - 20, cx - 12, cy + 20, cx + 21, cy, fg);
  } else if (!strcmp(t.kind, "next")) {
    tft.fillTriangle(cx - 18, cy - 18, cx - 18, cy + 18, cx + 9, cy, fg);
    tft.fillRect(cx + 10, cy - 18, 6, 36, fg);
  } else if (!strcmp(t.kind, "prev")) {
    tft.fillTriangle(cx + 18, cy - 18, cx + 18, cy + 18, cx - 9, cy, fg);
    tft.fillRect(cx - 16, cy - 18, 6, 36, fg);
  } else if (!strcmp(t.kind, "volup") || !strcmp(t.kind, "voldown") || !strcmp(t.kind, "mute")) {
    drawSpeaker(cx, cy, fg);
    if (!strcmp(t.kind, "mute")) {
      for (int d = -2; d <= 2; d++) { tft.drawLine(cx + 6, cy - 9 + d, cx + 22, cy + 9 + d, fg); tft.drawLine(cx + 6, cy + 9 + d, cx + 22, cy - 9 + d, fg); }
    } else {
      tft.fillRect(cx + 6, cy - 3, 18, 6, fg);
      if (!strcmp(t.kind, "volup")) tft.fillRect(cx + 12, cy - 9, 6, 18, fg);
    }
  } else if (!strcmp(t.kind, "txt") && t.text[0]) {
    tft.setTextColor(fg);
    tft.setTextDatum(middle_center);
    const lgfx::IFont *fonts[] = {&fonts::FreeSansBold24pt7b, &fonts::FreeSansBold18pt7b, &fonts::FreeSansBold12pt7b, &fonts::Font2};
    for (auto f : fonts) {
      tft.setFont(f);
      if (tft.textWidth(t.text) <= w - 16 || f == &fonts::Font2) break;
    }
    tft.drawString(t.text, cx, cy);
  }
}

static void drawTile(uint8_t k, bool pressed) {
  const Tile &t = tiles[k];
  int x = tileX(k), y = tileY(k), w = tileW(), h = tileH();
  bool empty = tileEmpty(k);
  maskTile(k);
  if (empty) {
    tft.fillRect(x, y, w, h, bgLight() ? TFT_BLACK : TFT_WHITE);
  } else if (haveFace[k] && drawFace(k, x, y)) {
    if (pressed) {   // pressed: the app's press colour as a ring
      uint16_t pc = rgb(pressColor);
      for (int i = 0; i < 4; i++) tft.drawRoundRect(x + i, y + i, w - 2 * i, h - 2 * i, FACE_R - i, pc);
    }
  } else {
    uint32_t base = pressed ? pressColor : t.color;
    float f = pressed ? 1.0f : 0.78f;
    uint16_t fg = isLight(base, f) ? TFT_BLACK : TFT_WHITE;
    int inset = pressed ? 4 : 0;
    tft.fillRect(x, y, w, h, rgb(base, f * 0.8f));   // what shows in the corners when pressed
    tft.fillRoundRect(x + inset, y + inset, w - 2 * inset, h - 2 * inset, FACE_R, rgb(base, f));
    if (!pressed) tft.fillRoundRect(x + 3, y + 3, w - 6, h / 2 - 3, FACE_R - 3, rgb(base, 0.86f));
    int gy = y + h / 2 - (t.label[0] ? 14 : 0);
    drawGlyph(t, x + w / 2, gy, w, fg);
    if (t.label[0]) {
      tft.setFont(&fonts::FreeSans12pt7b);
      tft.setTextColor(fg);
      tft.setTextDatum(bottom_center);
      String s = t.label;
      while (s.length() > 1 && tft.textWidth(s) > w - 12) s.remove(s.length() - 1);
      tft.drawString(s, x + w / 2, y + h - 10);
    }
  }
  composeRect(x, y, w, h);
}

static const char *WD[] = {"dom", "seg", "ter", "qua", "qui", "sex", "sab"};
static const char *MO[] = {"jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"};
static bool nowTm(struct tm &t) {
  if (!clockBase) return false;
  time_t n = (time_t)(clockBase + (millis() - clockAt) / 1000);
  gmtime_r(&n, &t);
  return true;
}

// The status bar: background band + text, built off screen and copied in one go (no flicker
// while the wallpaper moves).
static LGFX_Sprite band;
static void drawHeader() {
  if (covered()) return;
  int bh = gridTop() - 2;
  if (bh <= 0) return;
  if (band.width() != SCR_W || band.height() != bh) { band.deleteSprite(); band.setColorDepth(16); band.setPsram(false); band.createSprite(SCR_W, bh); }
  uint16_t *bb = (uint16_t *)band.getBuffer();
  if (!bb) return;
  bool lt = bgLight();
  // the background, with a soft shade from the top on dark wallpapers (text stays readable)
  for (int y = 0; y < bh; y++) {
    uint8_t shade = (!lt && hdrOn()) ? (uint8_t)(110 * (bh - y) / bh) : 0;
    for (int x = 0; x < SCR_W; x++) {
      uint16_t v = bgAt(x, y);
      bb[y * SCR_W + x] = shade ? blend(0, v, shade) : v;
    }
  }
  if (hdrOn()) {
    int y = bh / 2 + 1;
    uint16_t fg = lt ? band.color565(0x16, 0x16, 0x1a) : band.color565(0xff, 0xff, 0xff);
    uint16_t dim = lt ? band.color565(0x4a, 0x4a, 0x50) : band.color565(0xc8, 0xc8, 0xd0);
    struct tm t; bool ok = nowTm(t);
    char b[32];
    int xl = MARGIN + 6, xr = SCR_W - MARGIN - 6;
    if ((hdrMask & 2) && ok) {
      snprintf(b, sizeof b, "%02d:%02d", t.tm_hour, t.tm_min);
      band.setFont(&fonts::FreeSansBold12pt7b); band.setTextColor(fg); band.setTextDatum(middle_left); band.drawString(b, xl, y);
    }
    if (hdrMask & 8 && profileName[0]) {
      band.setFont(&fonts::FreeSansBold12pt7b); band.setTextColor(fg); band.setTextDatum(middle_center);
      String n = profileName;
      while (n.length() > 1 && band.textWidth(n) > 360) n.remove(n.length() - 1);
      band.drawString(n, SCR_W / 2, y);
    }
    if ((hdrMask & 4) && ok) {
      snprintf(b, sizeof b, "%s, %d %s", WD[t.tm_wday], t.tm_mday, MO[t.tm_mon]);
      band.setFont(&fonts::FreeSans12pt7b); band.setTextColor(dim); band.setTextDatum(middle_right); band.drawString(b, xr, y);
    }
    if (ok) lastMinute = t.tm_min;
  }
  markScreen(0, 0, SCR_W, bh);
  for (int y = 0; y < bh; y++) for (int x = 0; x < SCR_W; x++) fbPut(x, y, bb[y * SCR_W + x]);
}

static void drawAll() {
  if (covered()) { for (uint8_t k = 0; k < KEYS; k++) tileDirty[k] = true; return; }
  buildMask();
  tft.fillScreen(TFT_BLACK);
  for (uint8_t k = 0; k < KEYS; k++) { tileDirty[k] = false; drawTile(k, k == touched); }
  int top = max(0, gridTop() - 2);
  composeRect(0, top, SCR_W, SCR_H - top, true);   // gaps and margins
  drawHeader();
}

static void drawDirty() {
  if (covered()) return;
  for (uint8_t k = 0; k < KEYS; k++) if (tileDirty[k]) { drawTile(k, k == touched); tileDirty[k] = false; }
}

// One wallpaper animation step: only the background between and around the tiles is redrawn.
static void animStep() {
  if (wallMode != WALL_ANIM || covered() || !low) return;
  renderLow(presetById(wallPreset), WALL_T);
  int top = max(0, gridTop() - 2);
  animFrame = true;
  composeRect(0, top, SCR_W, SCR_H - top, true);
  drawHeader();
  animFrame = false;
}

// The picture wallpaper: decoded once into PSRAM.
static bool loadWallPic(const char *hash) {
  File f = LittleFS.open(String("/w/") + hash, "r");
  if (!f) return false;
  size_t n = f.size();
  if (n == 0 || n > STAGE_MAX) { f.close(); return false; }
  f.read(stage, n); f.close();
  if (!wallPic) {
    wallSprite.setColorDepth(16); wallSprite.setPsram(true);
    if (!wallSprite.createSprite(SCR_W, SCR_H)) return false;
    wallPic = (uint16_t *)wallSprite.getBuffer();
  }
  wallSprite.fillScreen(TFT_BLACK);
  wallSprite.drawJpg(stage, n, 0, 0);
  stageLen = 0; stageHash[0] = '\0';
  return true;
}
static void saveWallPic(const char *hash, const uint8_t *data, size_t n) {
  File dir = LittleFS.open("/w");   // keep only the newest picture
  if (dir) {
    for (File f = dir.openNextFile(); f; f = dir.openNextFile()) { String p = String("/w/") + f.name(); f.close(); LittleFS.remove(p); }
    dir.close();
  }
  File f = LittleFS.open(String("/w/") + hash, "w");
  if (f) { f.write(data, n); f.close(); }
}

static void applyBrightness() { /* the 4.3B backlight is on/off only (CH422G); nothing to dim */ }

static void splash() {
  markScreen(0, 0, SCR_W, SCR_H);
  scr.fillScreen(TFT_BLACK);
  int cx = SCR_W / 2, cy = SCR_H / 2 - 20;
  static const float r[12] = {1.55, 1.3, 1.7, 1.42, 1.38, 1.72, 1.28, 1.6, 1.68, 1.45, 1.58, 1.25};
  for (int i = 0; i < 12; i++) scr.fillCircle(cx - 33 + (i % 4) * 22, cy - 22 + (i / 4) * 22, r[i] * 4.6, TFT_WHITE);
  scr.setTextColor(TFT_WHITE);
  scr.setTextDatum(middle_center);
  scr.setFont(&fonts::FreeSansBold18pt7b);
  scr.drawString("DIV Deck Pro", cx, cy + 80);
}

// ---------------------------------------------------------------- touch
static int8_t tileAt(int x, int y) {
  for (uint8_t k = 0; k < KEYS; k++) {
    int tx = tileX(k), ty = tileY(k);
    if (x >= tx - GAP / 2 && x < tx + tileW() + GAP / 2 && y >= ty - GAP / 2 && y < ty + tileH() + GAP / 2) return k;
  }
  return -1;
}
// ---------------------------------------------------------------- lock screen
// Swipe down from the top edge locks the deck (no key presses, the logo breathes, light dims).
// Swipe up anywhere unlocks.
static const int8_t LOGO_N = 12;
static const float LOGO_R[LOGO_N] = {1.55, 1.3, 1.7, 1.42, 1.38, 1.72, 1.28, 1.6, 1.68, 1.45, 1.58, 1.25};

static void drawLockFrame(bool full) {
  int cx = scr.width() / 2, cy = scr.height() / 2 + 4;
  if (full) markScreen(0, 0, SCR_W, SCR_H); else markScreen(cx - 64, cy - 48, 130, 130);
  scr.startWrite();
  if (full) {
    scr.fillScreen(TFT_BLACK);
    scr.setTextColor(TFT_WHITE); scr.setTextDatum(middle_center);
    scr.setFont(&fonts::FreeSansBold12pt7b);
    scr.drawString("DIV Deck Pro", cx, cy + 92);
    struct tm t;
    if (nowTm(t)) {                                  // the time, big, above the logo
      char b[24];
      snprintf(b, sizeof b, "%02d:%02d", t.tm_hour, t.tm_min);
      scr.setFont(&fonts::FreeSansBold24pt7b); scr.setTextColor(TFT_WHITE);
      scr.drawString(b, cx, 52);
      snprintf(b, sizeof b, "%s, %d %s", WD[t.tm_wday], t.tm_mday, MO[t.tm_mon]);
      scr.setFont(&fonts::FreeSans9pt7b); scr.setTextColor(scr.color565(0x8a, 0x8a, 0x90));
      scr.drawString(b, cx, 96);
      lastMinute = t.tm_min;
    }
    scr.setTextColor(scr.color565(0x60, 0x60, 0x66));
    scr.setFont(&fonts::FreeSans9pt7b);
    if (waiting && !locked) {
      if (otherApp()) {
        int x0 = cx - OB_W / 2;
        scr.fillRoundRect(x0, OB_Y, OB_W, OB_H, OB_H / 2, scr.color565(0x3e, 0x4d, 0x41));   // Giardino green
        scr.setTextColor(scr.color565(0xf8, 0xfa, 0xf6));
        scr.drawString("Painel Casa Giardino", cx, OB_Y + OB_H / 2);
      }
      scr.setTextColor(scr.color565(0xd8, 0xd8, 0xdc));
      scr.drawString("Abra o app DIV Deck no computador", cx, scr.height() - 38);
      scr.setTextColor(scr.color565(0x60, 0x60, 0x66));
      scr.drawString("a aguardar ligacao...", cx, scr.height() - 18);
    } else {
      scr.drawString("deslize para cima para desbloquear", cx, scr.height() - 18);
    }
  }
  float t = lockFrame * 0.11f;
  for (int i = 0; i < LOGO_N; i++) {
    int col = i % 4, row = i / 4;
    int x = cx - 48 + col * 32, y = cy - 32 + row * 32;
    float wave = 0.5f + 0.5f * sinf(t - (col + row) * 0.7f);       // diagonal ripple through the grid
    float r = LOGO_R[i] * (5.0f + 2.2f * wave);
    uint8_t v = 150 + 105 * wave;
    scr.fillRect(x - 15, y - 15, 31, 31, TFT_BLACK);
    scr.fillCircle(x, y, (int)(r + 0.5f), scr.color565(v, v, v));
  }
  scr.endWrite();
}

static void setLocked(bool on) {
  if (on == locked) return;
  locked = on;
  if (touched >= 0) { Serial.printf("U %d\n", touched); touched = -1; }
  Serial.printf("LOCK %d\n", on ? 1 : 0);
  if (on) {
    lockFrame = 0;
    drawLockFrame(true);
  } else {
    applyBrightness();
    if (waiting) drawLockFrame(true); else drawAll();
  }
}

static bool inOtherButton(int x, int y) {
  int x0 = scr.width() / 2 - OB_W / 2;
  return otherApp() && x >= x0 && x < x0 + OB_W && y >= OB_Y && y < OB_Y + OB_H;
}

static void pollTouch() {
  static uint8_t hits = 0, misses = 0;
  static int8_t candidate = -1;
  static bool tracking = false, edge = false;
  static int sy = 0;
  struct { int x, y; } tp = {0, 0};
  bool down = readTouch(tp.x, tp.y);

  // gestures
  if (waiting && !locked) {                 // nothing to press until the app is connected,
    if (down && inOtherButton(tp.x, tp.y)) bootOther(true);   // but the other firmware
    return;
  }
  if (down && !tracking) { tracking = true; sy = tp.y; edge = !locked && tp.y < 30; }
  if (down && tracking) {
    if (edge && tp.y - sy > 100) { edge = false; setLocked(true); }
    else if (locked && sy - tp.y > 110) { setLocked(false); tracking = true; edge = false; sy = -1000; }
  }
  if (!down && tracking && ++misses >= 3) { tracking = false; edge = false; }
  if (locked || edge || sy == -1000) {        // no key presses while locked or swiping from the edge
    if (!down) { if (!tracking) sy = 0; misses = min<uint8_t>(misses, 3); }
    candidate = -1; hits = 0;
    if (!tracking) misses = 0;
    return;
  }

  int8_t k = down ? tileAt(tp.x, tp.y) : -1;
  if (down && k >= 0) {
    misses = 0;
    if (touched >= 0) return;               // already holding a tile: ignore sliding
    if (k == candidate) hits++; else { candidate = k; hits = 1; }
    if (hits >= 2) {                         // two readings in a row on the same tile
      touched = k;
      Serial.printf("D %d\n", k);
      drawTile(k, true);
    }
  } else {
    candidate = -1; hits = 0;
    if (touched >= 0 && misses >= 3) {       // ~45 ms without touch = released
      int8_t k0 = touched; touched = -1; misses = 0;
      Serial.printf("U %d\n", k0);
      drawTile(k0, false);
    }
  }
}

// ---------------------------------------------------------------- serial protocol
static void hello() {
  // RST: why the chip last restarted (1 power-on, 3 software, 4 crash, 6/7 watchdog, 9 brownout);
  // FACES: cached / room. Diagnostics only, the app ignores them.
  Serial.printf("HELLO DIVDECK %s KEYS=%u MODEL=PRO43 ID=%012llx RST=%d FACES=%d/%d RAM=%d/%d\n", DIVDECK_VERSION, KEYS,
                ESP.getEfuseMac(), (int)esp_reset_reason(), cacheCount, cacheCap, ramCount, ramCap);
}

static bool parseHex(const char *s, uint32_t &out) {
  if (!s || strlen(s) != 6) return false;
  char *end;
  out = strtoul(s, &end, 16);
  return *end == '\0';
}

// splits "<cmd> <rest>"; rest may contain spaces
static void handleLine(char *line) {
  char *rest = strchr(line, ' ');
  if (rest) *rest++ = '\0';
  const char *cmd = line;
  uint32_t col;
  auto keyArg = [&](char *&p) -> int {        // parses "<k>" and advances p past it
    if (!p) return -1;
    int k = atoi(p);
    char *sp = strchr(p, ' ');
    p = sp ? sp + 1 : p + strlen(p);
    return (k >= 0 && k < KEYS) ? k : -1;
  };

  if (!strcmp(cmd, "PING")) {
    lastPing = millis(); hostSeen = true;
    Serial.println("PONG");
  } else if (!strcmp(cmd, "HELLO")) {
    lastPing = millis(); hostSeen = true;
    offerMark = useClock; wantsOut = 0;   // the app offers again every face it still uses ("IP"); the rest is stale
    hello();
  } else if (!strcmp(cmd, "L")) {
    int k = keyArg(rest);
    if (k < 0 || !parseHex(rest, col)) { Serial.println("ERR key"); return; }
    if (tiles[k].color != col) { tiles[k].color = col; tileDirty[k] = true; }
    Serial.println("OK");
  } else if (!strcmp(cmd, "A") && parseHex(rest, col)) {
    for (uint8_t k = 0; k < KEYS; k++) { tiles[k].color = col; tileDirty[k] = true; }
    Serial.println("OK");
  } else if (!strcmp(cmd, "K") && parseHex(rest, col)) {   // background colour of the active profile
    if (col != bgColor) { bgColor = col; saveSoon(); fullRedraw = true; }   // drawn once, on the "R" that ends the profile
    Serial.println("OK");
  } else if (!strcmp(cmd, "P") && parseHex(rest, col)) {
    pressColor = col; Serial.println("OK");
  } else if (!strcmp(cmd, "B") && rest) {
    brightness = constrain(atoi(rest), 0, 96); applyBrightness(); Serial.println("OK");
  } else if (!strcmp(cmd, "T")) {
    int k = keyArg(rest);
    if (k < 0) { Serial.println("ERR key"); return; }
    if (strncmp(tiles[k].label, rest, sizeof tiles[k].label - 1)) { strlcpy(tiles[k].label, rest, sizeof tiles[k].label); tileDirty[k] = true; }
    Serial.println("OK");
  } else if (!strcmp(cmd, "G")) {
    int k = keyArg(rest);
    if (k < 0) { Serial.println("ERR key"); return; }
    char kind[8] = "none";
    const char *txt = "";
    char *sp = strchr(rest, ' ');
    if (sp) { *sp = '\0'; txt = sp + 1; }
    strlcpy(kind, rest[0] ? rest : "none", sizeof kind);
    if (strcmp(tiles[k].kind, kind) || strcmp(tiles[k].text, txt)) {
      strlcpy(tiles[k].kind, kind, sizeof tiles[k].kind);
      strlcpy(tiles[k].text, txt, sizeof tiles[k].text);
      tileDirty[k] = true;
    }
    Serial.println("OK");
  } else if (!strcmp(cmd, "IH")) {
    int k = keyArg(rest);
    if (k < 0) { Serial.println("ERR key"); return; }
    const char *h = (rest && rest[0] && strcmp(rest, "-")) ? rest : "";
    if (strcmp(tiles[k].icon, h)) {
      strlcpy(tiles[k].icon, h, sizeof tiles[k].icon);
      tileDirty[k] = true;
    }
    if (!loadIcon(k) && h[0]) { Serial.printf("NEED %s\n", h); return; }
    Serial.println("OK");
  } else if (!strcmp(cmd, "IP") && rest) {          // prefetch offer: ask for it only if we don't have it
    if (!fsOk || strlen(rest) >= sizeof stageHash) return;
    int i = cacheFind(rest);
    if (i >= 0) { cache[i].used = ++useClock; return; }   // still wanted: not stale
    int room = cacheCap - cacheCount - wantsOut;   // free slots + stale faces, minus the ones already asked for
    for (int j = 0; room <= 0 && j < cacheCount; j++) if (cache[j].used <= offerMark && !onScreen(cache[j].hash)) room++;
    if (room > 0) { wantsOut++; Serial.printf("WANT %s\n", rest); }
  } else if (!strcmp(cmd, "IB") && rest) {          // face chunk -> RAM (no flash writes per chunk)
    char *sp = strchr(rest, ' ');
    if (!sp) return;
    *sp = '\0';
    if (strcmp(stageHash, rest)) { strlcpy(stageHash, rest, sizeof stageHash); stageLen = 0; }
    size_t n = 0;
    if (!stage || stageLen > STAGE_MAX ||
        mbedtls_base64_decode(stage + stageLen, STAGE_MAX - stageLen, &n, (const unsigned char *)sp + 1, strlen(sp + 1)) != 0) {
      stageLen = STAGE_MAX + 1;   // poisoned: IE will report it
      return;
    }
    stageLen += n;
  } else if (!strcmp(cmd, "IE") && rest && wallMode == WALL_IMAGE && !strcmp(rest, wallHash)) {   // the wallpaper picture
    if (strcmp(stageHash, rest) || stageLen == 0 || stageLen > STAGE_MAX) { stageHash[0] = '\0'; Serial.printf("FAIL %s\n", rest); return; }
    if (fsOk) saveWallPic(rest, stage, stageLen);
    if (loadWallPic(rest) && !covered()) drawAll();
    stageHash[0] = '\0'; stageLen = 0;
    Serial.printf("SAVED %s\n", rest);
  } else if (!strcmp(cmd, "IE") && rest) {          // face complete: show it now, then keep it in flash
    if (strcmp(stageHash, rest) || stageLen != ICON_BYTES) { stageHash[0] = '\0'; Serial.printf("FAIL %s\n", rest); return; }
    for (uint8_t k = 0; k < KEYS; k++) if (!strcmp(tiles[k].icon, rest)) {
      haveFace[k] = true; tileDirty[k] = covered();
      if (covered()) continue;
      int x = tileX(k), y = tileY(k);
      maskTile(k);
      tft.pushImage(x, y, FACE_W, FACE_H, (const lgfx::swap565_t *)stage);
      composeRect(x, y, FACE_W, FACE_H);
    }
    if (wantsOut > 0 && !onScreen(rest)) wantsOut--;
    if (onScreen(rest)) ramPut(rest, stage);
    bool kept = cacheStore(rest, stage);
    if (!kept) for (uint8_t k = 0; k < KEYS; k++) if (!strcmp(tiles[k].icon, rest)) haveFace[k] = false;   // shown, but not kept
    stageHash[0] = '\0'; stageLen = 0;
    Serial.printf("SAVED %s\n", rest);
  } else if (!strcmp(cmd, "N")) {
    strlcpy(profileName, rest ? rest : "", sizeof profileName); drawHeader(); Serial.println("OK");
  } else if (!strcmp(cmd, "C") && rest) {          // local time, seconds since 1970 (in the user's zone)
    clockBase = atoll(rest); clockAt = millis(); drawHeader(); Serial.println("OK");
  } else if (!strcmp(cmd, "H") && rest) {          // status bar: bit0 on, bit1 time, bit2 date, bit3 profile
    uint8_t m = atoi(rest) & 0x0F;
    if (m != hdrMask) { hdrMask = m; saveSoon(); drawAll(); }
    Serial.println("OK");
  } else if (!strcmp(cmd, "O") && rest) {
    // "O 1" upright (default), "O 3" turned 180 degrees
    uint8_t r = atoi(rest) == 3 ? 2 : 0;
    if (r != rotation) {
      rotation = r; flipped = r == 2; scr.setRotation(rotation); saveSoon();   // kept, so boot/waiting screens match
      if (covered()) drawLockFrame(true); else drawAll();
    }
    Serial.println("OK");
  } else if (!strcmp(cmd, "W") && rest) {          // background: W c | W a <preset> | W i <hash>
    char m = rest[0];
    const char *arg = strlen(rest) > 2 ? rest + 2 : "";
    if (m == 'c') {
      if (wallMode != WALL_COLOR) { wallMode = WALL_COLOR; fullRedraw = true; saveSoon(); }
    } else if (m == 'a' && arg[0]) {
      if (wallMode != WALL_ANIM || strcmp(wallPreset, arg)) {
        wallMode = WALL_ANIM; strlcpy(wallPreset, presetById(arg).id, sizeof wallPreset);
        renderLow(presetById(wallPreset), WALL_T);
        fullRedraw = true; saveSoon();
      }
    } else if (m == 'i' && arg[0] && strlen(arg) < sizeof wallHash) {
      if (wallMode != WALL_IMAGE || strcmp(wallHash, arg)) {
        wallMode = WALL_IMAGE; strlcpy(wallHash, arg, sizeof wallHash); fullRedraw = true; saveSoon();
        if (!loadWallPic(wallHash)) { Serial.printf("NEED %s\n", wallHash); return; }
      }
    } else { Serial.println("ERR wall"); return; }
    Serial.println("OK");
  } else if (!strcmp(cmd, "R")) {
    if (fullRedraw) { fullRedraw = false; drawAll(); } else drawDirty();
    Serial.println("OK");
  } else if (!strcmp(cmd, "S")) {
    saveSoon(); Serial.println("OK");
  } else {
    Serial.println("ERR unknown");
  }
}

// USB in: a task on the other core moves everything into a big PSRAM ring as it arrives, so a
// tile face (~50 KB of IB lines) is never lost while this core is busy drawing a frame.
static const size_t RX_RING = 256 * 1024;
static uint8_t *rxRing = nullptr;
static volatile size_t rxHead = 0, rxTail = 0;
static void rxTask(void *) {
  for (;;) {
    int avail = Serial.available();
    size_t used = (rxHead - rxTail + RX_RING) % RX_RING, room = RX_RING - 1 - used;
    if (avail <= 0 || room == 0) { vTaskDelay(1); continue; }
    size_t n = min<size_t>(min<size_t>(avail, room), RX_RING - rxHead);
    n = Serial.read(rxRing + rxHead, n);
    __sync_synchronize();
    rxHead = (rxHead + n) % RX_RING;
  }
}
static int rxRead() {
  if (!rxRing) return Serial.available() ? Serial.read() : -1;
  if (rxTail == rxHead) return -1;
  int c = rxRing[rxTail];
  __sync_synchronize();
  rxTail = (rxTail + 1) % RX_RING;
  return c;
}
static bool rxPending() { return rxRing && rxTail != rxHead; }

static void pollSerial() {
  static char buf[1280];
  static uint16_t len = 0;
  for (int c; (c = rxRead()) >= 0;) {
    char ch = (char)c;
    if (ch == '\r') continue;
    if (ch == '\n') { buf[len] = '\0'; if (hostSeen) lastPing = millis(); handleLine(buf); len = 0; }   // any line from the app proves it is there
    else if (len < sizeof(buf) - 1) buf[len++] = ch;
  }
}

// ---------------------------------------------------------------- main
void setup() {
  Serial.setRxBufferSize(32768);   // a whole profile + face chunks arrive in bursts
  Serial.begin(115200);
  // Sharing the board: the bootloader rolls back to the other firmware unless this one says it
  // started fine (an app switched to with esp_ota_set_boot_partition is "pending" until then).
  esp_ota_mark_app_valid_cancel_rollback();
  rxRing = (uint8_t *)ps_malloc(RX_RING);
  if (rxRing) xTaskCreatePinnedToCore(rxTask, "usbrx", 4096, nullptr, 5, nullptr, 0);
  loadSettings();
  stage = (uint8_t *)ps_malloc(STAGE_MAX);
  low = (uint8_t *)ps_malloc(LW * LH * 3);
  fsOk = LittleFS.begin(true);
  if (fsOk) { LittleFS.mkdir("/i"); LittleFS.mkdir("/w"); cacheInit(); }
  ramInit();
  for (uint8_t k = 0; k < KEYS; k++) loadIcon(k);
  bool ok = displayInit();
  touchInit();
  flipped = rotation == 2;
  scr.setRotation(rotation);
  // the background chosen last time
  wallMode = (WallMode)min<uint8_t>(wallModeSaved, 2);
  strlcpy(wallPreset, presetById(wallPresetSaved).id, sizeof wallPreset);
  strlcpy(wallHash, wallHashSaved, sizeof wallHash);
  if (wallMode == WALL_IMAGE && !loadWallPic(wallHash)) wallMode = WALL_COLOR;
  if (wallMode == WALL_ANIM && low) renderLow(presetById(wallPreset), WALL_T);
  if (ok) {
    splash();
    present();
    delay(700);
    drawLockFrame(true);             // "open the app" until the app says HELLO
    present();
  }
  hello();
  if (!ok) Serial.println("ERR display");
  if (!gtAddr) Serial.println("ERR touch");
}

void loop() {
  static uint32_t lastTouch = 0;
  uint32_t now = millis();
  pollSerial();
  if (now - lastTouch >= 15) { lastTouch = now; pollTouch(); }
  static uint32_t lastClock = 0;
  if (now - lastClock >= 1000) {
    lastClock = now;
    struct tm t;
    if (nowTm(t) && t.tm_min != lastMinute) {
      if (locked) drawLockFrame(true); else drawHeader();
      lastMinute = t.tm_min;
    }
  }
  static uint32_t lastAnim = 0, lastWall = 0;
  if (covered() && now - lastAnim >= 33) { lastAnim = now; lockFrame++; drawLockFrame(false); }
  // The preset wallpapers are still pictures (WALL_T): redrawing the whole 800 x 480 screen every
  // frame only reached ~10 fps and took the PSRAM time the panel needs (glitch lines).
  (void)lastWall;
  // app connected or not: the keys only show (and work) while the app answers
  // read the clock again: pollSerial() above may have stamped lastPing after `now` was taken
  bool standalone = !hostSeen || (int32_t)(millis() - lastPing) > (int32_t)HOST_TIMEOUT_MS;
  static uint32_t waitingSince = 0;               // 0 = since boot
  if (standalone && !wasStandalone) waitingSince = millis();
  if (standalone && otherApp() && millis() - waitingSince > OTHER_AFTER_MS) bootOther(false);
  if (standalone != wasStandalone) {
    wasStandalone = standalone;
    if (touched >= 0) { Serial.printf("U %d\n", touched); touched = -1; }
    waiting = standalone;
    if (!locked) {
      if (waiting) { lockFrame = 0; drawLockFrame(true); }
      else drawAll();
    }
  }
  if (saveAt && millis() - saveAt > 2000) { saveAt = 0; saveSettings(); }
  present();
}
