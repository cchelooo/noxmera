# Archivos de la página de «Compartir enlace»

`build.mjs` los convierte, con el logo y los iconos del launcher, en
`../src/share-assets.mjs` (el Worker no lee archivos). Tras cambiar alguno:

```sh
node services/global/assets/build.mjs
```

- `OpenMonoNerd-*.woff2`: [OpenMono Nerd](https://openmono.com/) 1.001
  (`anomalyco/openmono`), SIL OFL 1.1 (`OpenMono_OFL.txt`), sin nombre reservado.
  Recortada de 1,3 MB a 17 KB por grosor con `subset-font.py` (fontTools y brotli):
  latín y cuatro iconos de Octicons (`Octicons_MIT.txt`). Uso:
  `python subset-font.py <original.woff2> <salida.woff2>`.
- El logotipo «Noxmera» va dibujado en `share-page.mjs`: «Press Start 2P» es un
  nombre reservado y no se puede servir recortada con él.
