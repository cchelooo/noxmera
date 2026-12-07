# Native interface fonts

Fonts are embedded in the GPUI executable and registered once at startup. They
do not require a system installation or a runtime network request.

- [Press Start 2P](https://github.com/google/fonts/tree/main/ofl/pressstart2p):
  branding, prominent headings, profile name and instance names.
- [Nunito](https://github.com/google/fonts/tree/main/ofl/nunito): controls and body
  text. The embedded Regular/Bold files are static instances at weights 400/700,
  generated with fontTools `instantiateVariableFont(..., updateFontNames=True)`.
  Static instances ensure GPUI selects the intended weight on every platform
  instead of using the variable file's ExtraLight default face.

The font sources were obtained from the official Google Fonts repository on 2026-10-06.
Their original SIL Open Font License files are stored beside the fonts. The
macOS bundle includes them in `Contents/Resources/FONT_LICENSES.txt`; include
these notices when distributing binaries on other platforms as well.

The combination follows the typographic hierarchy of [sammwy.com](https://sammwy.com/).
Console output and README code blocks retain a monospace font.
