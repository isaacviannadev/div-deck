// DIV Deck Pro firmware - ESP32-S3 SuperMini + 4" ST7796S touchscreen (MSP4021)
// The 15 "keys" are tiles drawn on the screen in a 5 x 3 grid. The DIV Deck app sends their
// colour, label and glyph; a touch on a tile is reported exactly like a key on the MX deck.
//
// Same line protocol as the MX deck (115200, USB CDC), plus a few commands for the screen:
//
//   device -> host
//     HELLO DIVDECK <version> KEYS=15 MODEL=PRO ID=<chip>   on boot and in reply to "HELLO"
//     D <k> / U <k>                       tile k touched / released (0 = top-left, row-major)
//     PONG, OK, ERR <reason>
//
//   host -> device
//     HELLO, PING                         identify / keep-alive (every ~2 s)
//     L <k> <rrggbb>                      tile colour            (drawn on R)
//     A <rrggbb>                          every tile colour      (drawn on R)
//     P <rrggbb>                          colour while touched
//     B <0-96>                            backlight
//     T <k> <text>                        tile label (ASCII, may be empty)
//     G <k> <kind> [text]                 big glyph: txt <text> | play | next | prev | volup | voldown | mute | none
//     N <text>                            profile name (shown when the app is gone)
//     O <1|3>                             1 = upright in the Pro case (default), 3 = turned 180 deg
//     IH <k> <hash|->                     tile icon (56x56 BGRA, stored in flash by hash). Unknown hash -> device answers "NEED <hash>"
//     IB <hash> <base64>                  a chunk of that icon (appended)
//     IE <hash>                           icon complete: stored and drawn on every tile waiting for it
//     R                                   redraw everything that changed
//     S                                   save tiles, backlight and rotation to flash
//
// Wiring (same as the Sentinela panel):
//   LCD 1 VCC->5V  2 GND  3 CS->10  4 RESET->3V3  5 DC->9  6 SDI->11  7 SCK->12  8 LED->15
//   9 SDO free  10 T_CLK->12  11 T_CS->3  12 T_DIN->11  13 T_DO->13  14 T_IRQ free

#include "soc/usb_serial_jtag_struct.h"
#include <Arduino.h>
#include <LovyanGFX.hpp>
#include <Preferences.h>
#include <LittleFS.h>
#include "mbedtls/base64.h"

#ifndef DIVDECK_VERSION
#define DIVDECK_VERSION "dev"
#endif

// One wire per ESP32 pin (jumper wires, no Y-splices): the touch controller gets its own SPI bus.
// ESP32-S3 SuperMini (9 pins per side: 5V GND 3V3 13 12 11 10 9 8 / TX RX 1 2 3 4 5 6 7).
#define PIN_SCK      12   // LCD SCK
#define PIN_MOSI     11   // LCD SDI
#define PIN_LCD_CS   10
#define PIN_LCD_DC    9
#define PIN_LCD_RST   8
#define PIN_BL        7   // LED (backlight PWM)
#define PIN_TOUCH_CS  3   // T_CS
#define PIN_T_CLK     4   // T_CLK
#define PIN_T_DIN     5   // T_DIN
#define PIN_T_DO      6   // T_DO
#define PIN_RGB      48

// If the colours come out inverted or red/blue swapped, flip these (same switches as the Sentinela test).
#define INVERT_COLOURS false
#define SWAP_RGB       false

static const uint8_t KEYS = 15, COLS = 5, ROWS = 3;
static const uint32_t HOST_TIMEOUT_MS = 15000;   // generous: macOS can delay a background app's PING by seconds

class LGFX : public lgfx::LGFX_Device {
  lgfx::Panel_ST7796 _panel; lgfx::Bus_SPI _bus; lgfx::Touch_XPT2046 _touch; lgfx::Light_PWM _light;
public:
  LGFX() {
    { auto c = _bus.config();
      c.spi_host = SPI2_HOST; c.spi_mode = 0;
      c.freq_write = 40000000; c.freq_read = 16000000;
      c.pin_sclk = PIN_SCK; c.pin_mosi = PIN_MOSI; c.pin_miso = -1; c.pin_dc = PIN_LCD_DC;
      _bus.config(c); _panel.setBus(&_bus); }
    { auto c = _panel.config();
      c.pin_cs = PIN_LCD_CS; c.pin_rst = PIN_LCD_RST; c.pin_busy = -1;
      c.panel_width = 320; c.panel_height = 480;
      c.readable = false; c.bus_shared = false;
      c.invert = INVERT_COLOURS; c.rgb_order = SWAP_RGB;
      _panel.config(c); }
    { auto c = _light.config();
      c.pin_bl = PIN_BL; c.invert = false; c.freq = 12000; c.pwm_channel = 7;
      _light.config(c); _panel.setLight(&_light); }
    { auto c = _touch.config();
      c.spi_host = SPI3_HOST; c.freq = 1000000; c.bus_shared = false;
      c.pin_sclk = PIN_T_CLK; c.pin_mosi = PIN_T_DIN; c.pin_miso = PIN_T_DO;
      c.pin_cs = PIN_TOUCH_CS; c.pin_int = -1;
      c.x_min = 300; c.x_max = 3900; c.y_min = 200; c.y_max = 3700;
      c.offset_rotation = 0;
      _touch.config(c); _panel.setTouch(&_touch); }
    setPanel(&_panel);
  }
};
static LGFX tft;
static Preferences prefs;

struct Tile {
  uint32_t color;
  char label[24];
  char kind[8];      // txt play next prev volup voldown mute none
  char text[16];
  char icon[12];     // icon hash ("" = none): file /i/<hash>
};
// Tile faces: the app renders each whole tile (background, icon, text, anti-aliased) as an
// 86 x 96 RGB565 (big-endian) picture, cached in flash by hash. Without one the deck draws its own.
static const int FACE_W = 86, FACE_H = 90;
static const size_t ICON_BYTES = FACE_W * FACE_H * 2;
static bool haveFace[KEYS];
static uint16_t faceBuf[FACE_W * FACE_H];
static uint8_t stage[FACE_W * FACE_H * 2 + 4];   // face being received
static size_t stageLen = 0;
static char stageHash[12] = "";
static bool fsOk = false;
static Tile tiles[KEYS];
static bool tileDirty[KEYS];
static char profileName[32] = "";
static uint32_t pressColor = 0xFFFFFF;
static uint32_t bgColor = 0x000000;
static bool fullRedraw = false;   // behind the tiles and the status bar (per profile, from the app: "K rrggbb")
static uint8_t brightness = 48, rotation = 3;   // 3: the Pro case holds the panel upside down
static uint32_t lastPing = 0;
static bool wasStandalone = true;
static int8_t touched = -1;
static bool locked = false;
static bool waiting = true;        // no app connected: the grid is hidden behind the "open the app" screen
static bool hostSeen = false;      // got a HELLO/PING since boot
static uint32_t lastHostByte = 0;  // any byte from the computer (see usbKick)
static inline bool covered() { return locked || waiting; }       // swipe down from the top edge: screen locked, logo animation
static uint32_t lockFrame = 0;
// status bar (like a phone): time, profile, date. The app sends the local time and what to show.
static uint8_t hdrMask = 0x0F;     // bit0 bar on, bit1 time, bit2 date, bit3 profile
static int64_t clockBase = 0;      // local time (s since epoch) at clockAt
static uint32_t clockAt = 0;
static int lastMinute = -1;

// ---------------------------------------------------------------- persistence
static void loadSettings() {
  prefs.begin("divpro", true);
  brightness = prefs.getUChar("bri", 48);
  rotation = prefs.getUChar("rot", 3);
  hdrMask = prefs.getUChar("hdr", 0x0F);
  pressColor = prefs.getUInt("press", 0xFFFFFF);
  bgColor = prefs.getUInt("bg", 0x000000);
  prefs.getString("name", profileName, sizeof profileName);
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
  prefs.begin("divpro", false);
  prefs.putUChar("bri", brightness);
  prefs.putUChar("rot", rotation);
  prefs.putUChar("hdr", hdrMask);
  prefs.putUInt("press", pressColor);
  prefs.putUInt("bg", bgColor);
  prefs.putString("name", profileName);
  prefs.putBytes("tiles2", tiles, sizeof tiles);
  prefs.end();
}

// ---------------------------------------------------------------- icons (flash cache by hash)
// The list of cached faces lives in RAM (built once at boot), so checking or making room for a
// face never walks the flash. Full cache: the face used longest ago goes first, never one on screen.
// Background prefetch ("IP") only fills free room or replaces faces the app no longer offers:
// it can't push out faces that profiles still use, so switching profiles never waits for a transfer.
static String iconPath(const char *hash) { return String("/i/") + hash; }

struct CacheEntry { char hash[12]; uint32_t used; };
static const int CACHE_MAX = 240;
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
static const int RAM_MAX = 96;
static RamFace ramFaces[RAM_MAX];
static int ramCount = 0, ramCap = 0;
static uint32_t ramClock = 0;

static void ramInit() {
  if (!psramFound()) return;
  long room = (long)ESP.getFreePsram() - 512 * 1024;   // leave some for everything else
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

static bool drawFace(uint8_t k, int x, int y) {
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

// ---------------------------------------------------------------- drawing
static const int MARGIN = 8, GAP = 8;
static int tileW() { return (tft.width() - 2 * MARGIN - (COLS - 1) * GAP) / COLS; }
static int tileH() { return FACE_H; }
static const int HDR_H = 22;
static bool hdrOn() { return hdrMask & 1; }
static int gridTop() {   // the 3 rows sit under the status bar, or centred without it
  int block = ROWS * tileH() + (ROWS - 1) * GAP;
  return hdrOn() ? tft.height() - MARGIN - block : (tft.height() - block) / 2;
}
static int tileX(uint8_t k) { return MARGIN + (k % COLS) * (tileW() + GAP); }
static int tileY(uint8_t k) { return gridTop() + (k / COLS) * (tileH() + GAP); }

static uint16_t rgb(uint32_t c, float f = 1.0f) {
  uint8_t r = ((c >> 16) & 0xFF) * f, g = ((c >> 8) & 0xFF) * f, b = (c & 0xFF) * f;
  return tft.color565(r, g, b);
}
static bool isLight(uint32_t c, float f) {
  float r = ((c >> 16) & 0xFF) * f, g = ((c >> 8) & 0xFF) * f, b = (c & 0xFF) * f;
  return 0.299f * r + 0.587f * g + 0.114f * b > 165;
}

static uint16_t bg565() { return rgb(bgColor); }
static bool bgLight() { return isLight(bgColor, 1.0f); }
static uint16_t emptyTile() {   // empty slot: a little lighter (or darker, on a light background) than the background
  uint8_t r = (bgColor >> 16) & 0xFF, g = (bgColor >> 8) & 0xFF, b = bgColor & 0xFF;
  auto mixc = [](uint8_t c, uint8_t t) { return (uint8_t)(c + (t - (int)c) * 0.09f); };
  uint8_t t = bgLight() ? 0 : 255;
  return tft.color565(mixc(r, t), mixc(g, t), mixc(b, t));
}

static void drawSpeaker(int cx, int cy, uint16_t col) {
  tft.fillRect(cx - 16, cy - 6, 7, 12, col);
  tft.fillTriangle(cx - 10, cy, cx - 1, cy - 12, cx - 1, cy + 12, col);
}

static void drawGlyph(const Tile &t, int cx, int cy, int w, uint16_t fg) {
  if (!strcmp(t.kind, "play")) {
    tft.fillTriangle(cx - 8, cy - 13, cx - 8, cy + 13, cx + 14, cy, fg);
  } else if (!strcmp(t.kind, "next")) {
    tft.fillTriangle(cx - 12, cy - 12, cx - 12, cy + 12, cx + 6, cy, fg);
    tft.fillRect(cx + 7, cy - 12, 4, 24, fg);
  } else if (!strcmp(t.kind, "prev")) {
    tft.fillTriangle(cx + 12, cy - 12, cx + 12, cy + 12, cx - 6, cy, fg);
    tft.fillRect(cx - 11, cy - 12, 4, 24, fg);
  } else if (!strcmp(t.kind, "volup") || !strcmp(t.kind, "voldown") || !strcmp(t.kind, "mute")) {
    drawSpeaker(cx, cy, fg);
    if (!strcmp(t.kind, "mute")) {
      for (int d = -1; d <= 1; d++) { tft.drawLine(cx + 4, cy - 6 + d, cx + 15, cy + 6 + d, fg); tft.drawLine(cx + 4, cy + 6 + d, cx + 15, cy - 6 + d, fg); }
    } else {
      tft.fillRect(cx + 4, cy - 2, 12, 4, fg);
      if (!strcmp(t.kind, "volup")) tft.fillRect(cx + 8, cy - 6, 4, 12, fg);
    }
  } else if (!strcmp(t.kind, "txt") && t.text[0]) {
    tft.setTextColor(fg);
    tft.setTextDatum(middle_center);
    const lgfx::IFont *fonts[] = {&fonts::FreeSansBold18pt7b, &fonts::FreeSansBold12pt7b, &fonts::FreeSansBold9pt7b, &fonts::Font0};
    for (auto f : fonts) {
      tft.setFont(f);
      if (tft.textWidth(t.text) <= w - 12 || f == &fonts::Font0) break;
    }
    tft.drawString(t.text, cx, cy);
  }
}

static void drawTile(uint8_t k, bool pressed) {
  const Tile &t = tiles[k];
  int x = tileX(k), y = tileY(k), w = tileW(), h = tileH();
  bool empty = !strcmp(t.kind, "none") && !t.label[0];
  uint32_t base = pressed ? pressColor : t.color;
  float f = pressed ? 1.0f : 0.78f;
  uint16_t bg = empty ? emptyTile() : rgb(base, f);
  uint16_t fg = empty ? tft.color565(0x40, 0x40, 0x44) : (isLight(base, f) ? TFT_BLACK : TFT_WHITE);
  tft.fillRect(x - 2, y - 2, w + 4, h + 4, bg565());
  if (haveFace[k] && drawFace(k, x + (w - FACE_W) / 2, y + (h - FACE_H) / 2)) {
    if (pressed) {   // pressed: the app's press colour as a ring, plus a dimmed face
      uint16_t pc = rgb(pressColor);
      for (int i = 0; i < 3; i++) tft.drawRoundRect(x + i, y + i, w - 2 * i, h - 2 * i, 14 - i, pc);
    }
    return;
  }
  int inset = pressed ? 3 : 0;   // pressed tiles shrink a little
  tft.fillRoundRect(x + inset, y + inset, w - 2 * inset, h - 2 * inset, 14, bg);
  if (empty) return;
  // soft highlight on the top half, like the app
  if (!pressed) tft.fillRoundRect(x + 2, y + 2, w - 4, h / 2 - 2, 12, rgb(base, 0.86f));
  int gy = y + h / 2 - (t.label[0] ? 9 : 0);
  drawGlyph(t, x + w / 2, gy, w, fg);
  if (t.label[0]) {
    tft.setFont(&fonts::FreeSans9pt7b);
    tft.setTextColor(fg);
    tft.setTextDatum(bottom_center);
    String s = t.label;
    while (s.length() > 1 && tft.textWidth(s) > w - 8) s.remove(s.length() - 1);
    tft.drawString(s, x + w / 2, y + h - 7);
  }
}

static const char *WD[] = {"dom", "seg", "ter", "qua", "qui", "sex", "sab"};
static const char *MO[] = {"jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"};
static bool nowTm(struct tm &t) {
  if (!clockBase) return false;
  time_t n = (time_t)(clockBase + (millis() - clockAt) / 1000);
  gmtime_r(&n, &t);
  return true;
}
static void drawHeader() {
  if (!hdrOn() || covered()) return;
  int w = tft.width(), y = HDR_H / 2 + 2;
  tft.startWrite();
  tft.fillRect(0, 0, w, gridTop() - 2, bg565());
  tft.setFont(&fonts::Font2);
  bool lt = bgLight();
  uint16_t fg = lt ? tft.color565(0x1c, 0x1c, 0x20) : tft.color565(0xd8, 0xd8, 0xdc), dim = lt ? tft.color565(0x55, 0x55, 0x5a) : tft.color565(0x8a, 0x8a, 0x90);
  struct tm t; bool ok = nowTm(t);
  char b[24];
  if ((hdrMask & 2) && ok) {
    snprintf(b, sizeof b, "%02d:%02d", t.tm_hour, t.tm_min);
    tft.setTextColor(fg); tft.setTextDatum(middle_left); tft.drawString(b, MARGIN + 2, y);
  }
  if (hdrMask & 8 && profileName[0]) {
    tft.setTextColor(fg); tft.setTextDatum(middle_center); tft.drawString(profileName, w / 2, y);
  }
  if ((hdrMask & 4) && ok) {
    snprintf(b, sizeof b, "%s %d %s", WD[t.tm_wday], t.tm_mday, MO[t.tm_mon]);
    tft.setTextColor(dim); tft.setTextDatum(middle_right); tft.drawString(b, w - MARGIN - 2, y);
  }
  tft.endWrite();
  if (ok) lastMinute = t.tm_min;
}

static void drawAll() {
  if (covered()) { for (uint8_t k = 0; k < KEYS; k++) tileDirty[k] = true; return; }
  tft.startWrite();
  tft.fillScreen(bg565());
  for (uint8_t k = 0; k < KEYS; k++) { drawTile(k, k == touched); tileDirty[k] = false; }
  tft.endWrite();
  drawHeader();
}

static void drawDirty() {
  if (covered()) return;
  tft.startWrite();
  for (uint8_t k = 0; k < KEYS; k++) if (tileDirty[k]) { drawTile(k, k == touched); tileDirty[k] = false; }
  tft.endWrite();
}

static void applyBrightness() { tft.setBrightness(map(min<uint8_t>(brightness, 96), 0, 96, 8, 255)); }

static void splash() {
  tft.fillScreen(TFT_BLACK);
  // the DIV Deck dot grid
  int cx = tft.width() / 2, cy = tft.height() / 2 - 14;
  static const float r[12] = {1.55, 1.3, 1.7, 1.42, 1.38, 1.72, 1.28, 1.6, 1.68, 1.45, 1.58, 1.25};
  for (int i = 0; i < 12; i++) tft.fillCircle(cx - 22 + (i % 4) * 15, cy - 15 + (i / 4) * 15, r[i] * 3.2, TFT_WHITE);
  tft.setTextColor(TFT_WHITE);
  tft.setTextDatum(middle_center);
  tft.setFont(&fonts::FreeSansBold12pt7b);
  tft.drawString("DIV Deck Pro", cx, cy + 50);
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
  int cx = tft.width() / 2, cy = tft.height() / 2 + 4;
  tft.startWrite();
  if (full) {
    tft.fillScreen(TFT_BLACK);
    tft.setTextColor(TFT_WHITE); tft.setTextDatum(middle_center);
    tft.setFont(&fonts::FreeSansBold12pt7b);
    tft.drawString("DIV Deck Pro", cx, cy + 66);
    struct tm t;
    if (nowTm(t)) {                                  // the time, big, above the logo
      char b[24];
      snprintf(b, sizeof b, "%02d:%02d", t.tm_hour, t.tm_min);
      tft.setFont(&fonts::FreeSansBold18pt7b); tft.setTextColor(TFT_WHITE);
      tft.drawString(b, cx, 34);
      snprintf(b, sizeof b, "%s, %d %s", WD[t.tm_wday], t.tm_mday, MO[t.tm_mon]);
      tft.setFont(&fonts::Font2); tft.setTextColor(tft.color565(0x8a, 0x8a, 0x90));
      tft.drawString(b, cx, 62);
      lastMinute = t.tm_min;
    }
    tft.setTextColor(tft.color565(0x60, 0x60, 0x66));
    tft.setFont(&fonts::Font2);
    if (waiting && !locked) {
      tft.setTextColor(tft.color565(0xd8, 0xd8, 0xdc));
      tft.drawString("Abra o app DIV Deck no computador", cx, tft.height() - 38);
      tft.setTextColor(tft.color565(0x60, 0x60, 0x66));
      tft.drawString("a aguardar ligacao...", cx, tft.height() - 18);
    } else {
      tft.drawString("deslize para cima para desbloquear", cx, tft.height() - 18);
    }
  }
  float t = lockFrame * 0.11f;
  for (int i = 0; i < LOGO_N; i++) {
    int col = i % 4, row = i / 4;
    int x = cx - 33 + col * 22, y = cy - 22 + row * 22;
    float wave = 0.5f + 0.5f * sinf(t - (col + row) * 0.7f);       // diagonal ripple through the grid
    float r = LOGO_R[i] * (3.4f + 1.5f * wave);
    uint8_t v = 150 + 105 * wave;
    tft.fillRect(x - 10, y - 10, 21, 21, TFT_BLACK);
    tft.fillCircle(x, y, (int)(r + 0.5f), tft.color565(v, v, v));
  }
  tft.endWrite();
}

static void setLocked(bool on) {
  if (on == locked) return;
  locked = on;
  if (touched >= 0) { Serial.printf("U %d\n", touched); touched = -1; }
  Serial.printf("LOCK %d\n", on ? 1 : 0);
  if (on) {
    tft.setBrightness(map(min<uint8_t>(brightness, 96), 0, 96, 8, 255) / 3 + 4);
    lockFrame = 0;
    drawLockFrame(true);
  } else {
    applyBrightness();
    if (waiting) drawLockFrame(true); else drawAll();
  }
}

static void pollTouch() {
  static uint8_t hits = 0, misses = 0;
  static int8_t candidate = -1;
  static bool tracking = false, edge = false;
  static int sy = 0;
  lgfx::touch_point_t tp;
  bool down = tft.getTouch(&tp) > 0;
  if (down) tp.x = tft.width() - 1 - tp.x;   // this panel's touch X runs the other way

  // gestures
  if (waiting && !locked) return;           // nothing to press until the app is connected
  if (down && !tracking) { tracking = true; sy = tp.y; edge = !locked && tp.y < 22; }
  if (down && tracking) {
    if (edge && tp.y - sy > 70) { edge = false; setLocked(true); }
    else if (locked && sy - tp.y > 80) { setLocked(false); tracking = true; edge = false; sy = -1000; }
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
      tft.startWrite(); drawTile(k, true); tft.endWrite();
    }
  } else {
    candidate = -1; hits = 0;
    if (touched >= 0 && misses >= 3) {       // ~45 ms without touch = released
      int8_t k0 = touched; touched = -1; misses = 0;
      Serial.printf("U %d\n", k0);
      tft.startWrite(); drawTile(k0, false); tft.endWrite();
    }
  }
}

// ---------------------------------------------------------------- serial protocol
static void hello() {
  // RST: why the chip last restarted (1 power-on, 3 software, 4 crash, 6/7 watchdog, 9 brownout);
  // FACES: cached / room. Diagnostics only, the app ignores them.
  Serial.printf("HELLO DIVDECK %s KEYS=%u MODEL=PRO ID=%012llx RST=%d FACES=%d/%d RAM=%d/%d\n", DIVDECK_VERSION, KEYS,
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
    if (col != bgColor) { bgColor = col; saveSettings(); fullRedraw = true; }   // drawn once, on the "R" that ends the profile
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
    if (stageLen > ICON_BYTES ||
        mbedtls_base64_decode(stage + stageLen, ICON_BYTES - stageLen, &n, (const unsigned char *)sp + 1, strlen(sp + 1)) != 0) {
      stageLen = ICON_BYTES + 1;   // poisoned: IE will report it
      return;
    }
    stageLen += n;
  } else if (!strcmp(cmd, "IE") && rest) {          // face complete: show it now, then keep it in flash
    if (strcmp(stageHash, rest) || stageLen != ICON_BYTES) { stageHash[0] = '\0'; Serial.printf("FAIL %s\n", rest); return; }
    tft.startWrite();
    for (uint8_t k = 0; k < KEYS; k++) if (!strcmp(tiles[k].icon, rest)) {
      haveFace[k] = true; tileDirty[k] = covered();
      if (covered()) continue;
      int x = tileX(k), y = tileY(k);
      tft.fillRect(x - 2, y - 2, tileW() + 4, tileH() + 4, bg565());
      tft.pushImage(x + (tileW() - FACE_W) / 2, y + (tileH() - FACE_H) / 2, FACE_W, FACE_H, (const lgfx::swap565_t *)stage);
    }
    tft.endWrite();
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
    if (m != hdrMask) { hdrMask = m; saveSettings(); drawAll(); }
    Serial.println("OK");
  } else if (!strcmp(cmd, "O") && rest) {
    // the app's "O 1" means upright as seen in the case, where the panel sits upside down
    uint8_t r = atoi(rest) == 3 ? 1 : 3;
    if (r != rotation) {
      rotation = r; tft.setRotation(rotation); saveSettings();   // kept, so boot/waiting screens match
      if (covered()) drawLockFrame(true); else drawAll();
    }
    Serial.println("OK");
  } else if (!strcmp(cmd, "R")) {
    if (fullRedraw) { fullRedraw = false; drawAll(); } else drawDirty();
    Serial.println("OK");
  } else if (!strcmp(cmd, "S")) {
    saveSettings(); Serial.println("OK");
  } else {
    Serial.println("ERR unknown");
  }
}

static void pollSerial() {
  static char buf[1280];
  static uint16_t len = 0;
  while (Serial.available()) {
    char ch = Serial.read();
    lastHostByte = millis();
    if (ch == '\r') continue;
    if (ch == '\n') { buf[len] = '\0'; if (hostSeen) lastPing = millis(); handleLine(buf); len = 0; }   // any line from the app proves it is there
    else if (len < sizeof(buf) - 1) buf[len++] = ch;
  }
}

// USB "replug" without touching the cable. After a computer boots, macOS sometimes can't open the
// deck's port ("Device error") until the cable is pulled and plugged again. If the computer is on the
// bus (USB frames arrive) but nothing has talked to us for a while, drop the D+ pull-up for a moment:
// the computer sees an unplug + plug and sets the port up from scratch. The app sends PING every 2 s,
// so this never fires while it is connected. Every 20 s for the first 3 min the computer is on the
// bus, then every 5 min (the app may only start after login).
static void usbKick() {
  static uint32_t lastKick = 0, onBusSince = 0, offSince = 0;
  static bool off = false;
  uint32_t now = millis();
  if (!HWCDC::isPlugged()) {             // no USB frames: computer off/asleep, or our own kick
    if (!off) { off = true; offSince = now; }
    return;
  }
  if (off) {
    off = false;
    // only a long silence means a computer that (re)started; a kick drops the bus for ~1 s
    if (now - offSince > 5000) { onBusSince = now; lastKick = now; }
  }
  uint32_t gap = (now - onBusSince) < 180000 ? 20000 : 300000;
  if (now - lastHostByte < gap || now - lastKick < gap) return;
  lastKick = now;
  USB_SERIAL_JTAG.conf0.pad_pull_override = 1;
  USB_SERIAL_JTAG.conf0.dp_pullup = 0;
  delay(200);
  USB_SERIAL_JTAG.conf0.dp_pullup = 1;
  USB_SERIAL_JTAG.conf0.pad_pull_override = 0;
}

// ---------------------------------------------------------------- main
void setup() {
  Serial.setRxBufferSize(32768);   // a whole profile + face chunks arrive in bursts
  Serial.begin(115200);
  neopixelWrite(PIN_RGB, 0, 0, 12);
  loadSettings();
  fsOk = LittleFS.begin(true);
  if (fsOk) { LittleFS.mkdir("/i"); cacheInit(); }
  ramInit();
  for (uint8_t k = 0; k < KEYS; k++) loadIcon(k);
  tft.init();
  tft.setRotation(rotation);
  applyBrightness();
  splash();
  delay(700);
  drawLockFrame(true);               // "open the app" until the app says HELLO
  neopixelWrite(PIN_RGB, 0, 0, 0);
  hello();
}

void loop() {
  static uint32_t lastTouch = 0;
  uint32_t now = millis();
  pollSerial();
  usbKick();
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
  static uint32_t lastAnim = 0;
  if (covered() && now - lastAnim >= 33) { lastAnim = now; lockFrame++; drawLockFrame(false); }
  // app connected or not: the keys only show (and work) while the app answers
  // read the clock again: pollSerial() above may have stamped lastPing after `now` was taken, and
  // `now - lastPing` would then wrap around to ~49 days and flash the "open the app" screen
  bool standalone = !hostSeen || (int32_t)(millis() - lastPing) > (int32_t)HOST_TIMEOUT_MS;
  if (standalone != wasStandalone) {
    wasStandalone = standalone;
    neopixelWrite(PIN_RGB, 0, standalone ? 0 : 6, 0);   // small status LED: green while connected
    if (touched >= 0) { Serial.printf("U %d\n", touched); touched = -1; }
    waiting = standalone;
    if (!locked) {
      if (waiting) { lockFrame = 0; drawLockFrame(true); }
      else drawAll();
    }
  }
}
