# DIV Deck Pro — firmware (Waveshare ESP32-S3-Touch-LCD-4.3B)

Placa: **Waveshare ESP32-S3-Touch-LCD-4.3B** (ESP32-S3-WROOM-1-N16R8, tela IPS 800 × 480 RGB, toque
capacitivo GT911). Nenhuma ligação a fazer: a tela e o toque já vêm na placa.

O deck mostra as mesmas 15 teclas do app em uma grelha 5 × 3 (cada tecla com 133 × 140 px). Atrás
delas fica o fundo do perfil, que pode ser:

- uma **cor**;
- uma **imagem** de 800 × 480, que o app envia uma vez e fica guardada no deck;
- um **fundo animado**: Ondas, Aurora, Dunas, Nebulosa, Lagoa ou Grafite. São as mesmas receitas
  das prévias do app, desenhadas no próprio deck a ~15 fps.

O protocolo serial é o mesmo do DIV Deck Touch (o deck responde `MODEL=PRO43`), mais o comando
`W` para o fundo. Os detalhes estão no topo de `src/main.cpp`.

## Gravar

Pelo [ESP Web Flasher](https://espressif.github.io/esptool-js/): ligue a placa no USB-C, clique em
Connect, escolha o endereço `0x0` e o arquivo `DIVDeckPro_firmware_<versão>_completo.bin`, e clique
em Program. Se a porta não aparecer, segure **BOOT**, aperte **RST** e solte BOOT.

Ou compile com o PlatformIO: `pio run -t upload`.

## Se algo não estiver certo

Ainda não foi testado com a placa na mão. As configurações vêm do exemplo da Waveshare para a 4.3B:
pinos RGB, 16 MHz, porches 8/8/4 e bounce buffer. O que ajustar em `src/main.cpp`:

- **Imagem tremida, deslocada ou com cores trocadas.** Troque `PCLK_ACTIVE_NEG` de 1 para 0.
- **Imagem "andando" para o lado.** Baixe `PCLK_HZ` para 14 ou 12 MHz.
- **Toque espelhado.** Ajuste em `readTouch()`.
- **O deck responde `ERR touch` no boot.** O GT911 não foi encontrado no I2C (pinos 8/9).
- **O deck responde `ERR display` no boot.** O painel RGB não foi criado (verifique a PSRAM OPI de
  8 MB no `platformio.ini`).

O brilho não é ajustável nesta placa: a luz de fundo é só liga/desliga, pelo expansor CH422G.
