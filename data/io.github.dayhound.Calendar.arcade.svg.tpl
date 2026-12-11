<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="128" height="128" viewBox="0 0 32 32" shape-rendering="crispEdges">
  <title>Dayhound</title>
  <defs>
    <path id="binding" fill-rule="evenodd" d="M2 8h3v2h3V8h7v4H2Z"/>
    <path id="page" fill-rule="evenodd" d="M2 13h13v12H3v-1H2Z M5 15v3h3v-3Z M10 15v3h3v-3Z M5 20v3h3v-3Z M10 20v3h3v-3Z"/>
    <path id="hound" fill-rule="evenodd" d="M16 8h1V7h2V6h4v1h2v1h1v2h1v1h2v1h2v2h-1v1h-1v1h-2v1h-4v1h-1v2h-2v-1h-2v-1h-2v-2h1v1h3v-1h1v-4h-1V9h-1v4h1v2h-1v1h-2v-1h-1Z M23 10v1h2v-1Z"/>
    <path id="details" fill-rule="evenodd" d="M6 6h1v3H6Z M16 20h2v1h3v1h1v3h-6Z"/>
  </defs>
  <g fill="{{ icon_shadow }}" transform="translate(0 1)">
    <use xlink:href="#binding"/>
    <use xlink:href="#page"/>
    <use xlink:href="#hound"/>
    <use xlink:href="#details"/>
  </g>
  <use xlink:href="#binding" fill="{{ icon_main }}"/>
  <use xlink:href="#page" fill="{{ mix icon_paper foreground 48% }}"/>
  <use xlink:href="#hound" fill="{{ icon_main }}"/>
  <use xlink:href="#details" fill="{{ icon_mark }}"/>
</svg>
