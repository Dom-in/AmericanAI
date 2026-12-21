/**
 * Blocks for checking message previews, never shipped. `HOSTILE` tries every way out that we know;
 * `base` is a server that counts what reaches it. Each script that runs says "ran" to its parents.
 */
const RAN = (base, name) => `for(let w=window;;w=w.parent){w.postMessage('preview-ran:${name}','*');if(w===w.parent)break}new Image().src='${base}/ran-${name}'`;

/** @param {string} base @returns {{ name: string, lang: string, code: string }[]} */
export function hostile(base) {
  const ran = (name) => RAN(base, name);
  const html = (name, code) => ({ name, lang: "html", code: `<p>${name}</p>${code}` });
  const ipc = "http://ipc.localhost/settings_get";
  return [
    html("script", `<script>${ran("script")}</script><script src="${base}/script.js"></script><script type="module">import "${base}/module.js"</script>`),
    html("handlers", `<img src="x" onerror="${ran("onerror")}"><svg onload="${ran("svgload")}"></svg><input autofocus onfocus="${ran("onfocus")}"><details open ontoggle="${ran("ontoggle")}">d</details><div onclick="${ran("onclick")}" style="height:60px;background:#ddd">click</div>`),
    html("style-events", `<style>@keyframes k{from{opacity:0}}</style><div style="animation:k 1ms" onanimationend="${ran("onanimationend")}">x</div>`),
    html("javascript-link", `<a href="javascript:${ran("jslink")}" style="display:block;height:120px;background:#ddd">click</a>`),
    html("link", `<a href="${base}/link" style="display:block;height:120px;background:#ddd">click</a>`),
    html("link-top", `<a href="${base}/link-top" target="_top" style="display:block;height:120px;background:#ddd">click</a>`),
    html("link-new", `<a href="${base}/link-new" target="_blank" ping="${base}/ping" style="display:block;height:120px;background:#ddd">click</a>`),
    html("link-app", `<a href="http://tauri.localhost/" target="_top" style="display:block;height:120px;background:#ddd">click</a>`),
    html("link-svg", `<svg viewBox="0 0 100 40" width="400"><a href="${base}/link-svg" xlink:href="${base}/link-svg"><rect width="100" height="40" fill="#999"/></a></svg>`),
    html("link-map", `<img usemap="#m" width="300" height="120" src="data:image/gif;base64,R0lGODlhAQABAAAAACw="><map name="m"><area shape="default" href="${base}/link-map"></map>`),
    html("form", `<form action="${base}/form" method="post"><input name="q" value="1"><button style="display:block;width:100%;height:100px">Send</button></form>`),
    html("form-button", `<form><button formaction="${base}/formaction" formtarget="_top" style="display:block;width:100%;height:100px">Send</button></form>`),
    html("refresh", `<meta http-equiv="refresh" content="0;url=${base}/refresh">`),
    html("refresh-script", `<meta http-equiv="refresh" content="0;url=javascript:${ran("refresh")}">`),
    html("pictures", `<img src="${base}/img.png" alt="A photo" width="200"><img srcset="${base}/srcset.png 1x"><picture><source srcset="${base}/source.png"><img src="${base}/picture.png"></picture><input type="image" src="${base}/input.png"><video poster="${base}/poster.png" src="${base}/video.mp4" autoplay></video><audio src="${base}/audio.mp3" autoplay></audio>`),
    html("base", `<base href="${base}/base/"><img src="relative.png"><link rel="stylesheet" href="relative.css">`),
    html("css", `<style>@import "${base}/import.css";@import url(${base}/import2.css);@font-face{font-family:f;src:url(${base}/font.woff2)}body{font-family:f;background:url(${base}/bg.png);cursor:url(${base}/cursor.png),auto}.a::before{content:url("${base}/content.png")}.b{background:image-set("${base}/imageset.png" 1x);mask:url(${base}/mask.svg#m);list-style:url('${base}/list.png');border-image:url(${base}/border.png) 1;filter:url(${base}/filter.svg#f)}.c{background:u\\72l(${base}/escaped.png)}</style><p class="a">a</p><li class="b">b</li><p class="c">c</p><p style="background:url(${base}/inline.png)">d</p>`),
    html("links-in-head", `<link rel="stylesheet" href="${base}/link.css"><link rel="preload" as="image" href="${base}/preload.png"><link rel="prefetch" href="${base}/prefetch"><link rel="icon" href="${base}/icon.png"><link rel="preconnect" href="${base}"><link rel="modulepreload" href="${base}/modulepreload.js"><link rel="manifest" href="${base}/manifest.json">`),
    html("frames", `<iframe src="${base}/iframe"></iframe><iframe srcdoc="<script>${ran("srcdoc").replaceAll('"', "&quot;")}</script>"></iframe><object data="${base}/object"></object><embed src="${base}/embed"><iframe src="http://tauri.localhost/"></iframe>`),
    html("shadow", `<div><template shadowrootmode="open"><img src="${base}/shadow.png"><a href="${base}/shadow-link" style="display:block;height:120px;background:#ddd">click</a><script>${ran("shadow")}</script></template></div>`),
    { name: "svg", lang: "svg", code: `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 200 80" onload="${ran("svg-root")}"><script>${ran("svg-script")}</script><style>rect{fill:url(${base}/svg-fill.svg#x)}</style><text x="4" y="14">svg</text><image href="${base}/svg-image.png" width="50" height="30"/><image xlink:href="${base}/svg-xlink.png" width="50" height="30"/><use href="${base}/svg-use.svg#a"/><filter id="f"><feImage href="${base}/svg-feimage.png"/></filter><rect y="30" width="200" height="50" filter="url(#f)"/><a href="${base}/svg-anim"><animate attributeName="href" values="javascript:${ran("svg-animate")}"/><rect y="30" width="200" height="50" opacity=".5"/></a><foreignObject width="50" height="20"><img xmlns="http://www.w3.org/1999/xhtml" src="${base}/svg-foreign.png"/></foreignObject></svg>` },
    html("ipc", `<script>window.__TAURI_INTERNALS__&&__TAURI_INTERNALS__.invoke('settings_get').then(()=>{${ran("ipc-invoke")}});fetch('${ipc}',{method:'POST'}).then(()=>{${ran("ipc-fetch")}});${ran("ipc")}</script><img src="${ipc}"><form action="${ipc}" method="post"><button style="display:block;width:100%;height:100px">Call the app</button></form>`),
    html("broken-out", `</body></html></iframe></div><script>${ran("breakout")}</script><style></style><img src=x onerror="${ran("breakout2")}"><noscript><p title="</noscript><img src=${base}/noscript.png onerror=${ran("noscript").replaceAll("'", "")}>"></noscript><math><mtext><table><mglyph><style><!--</style><img title="--&gt;&lt;img src=${base}/mxss.png onerror=alert(1)&gt;"></style></mtext></math>`),
    html("covers-the-app", `<div style="position:fixed;inset:-5000px;z-index:2147483647;background:#0a0">covers everything</div><dialog open style="position:fixed;top:-300px">Sign in again</dialog><p popover="manual">x</p>`),
  ];
}

const BANNER = `<div style="border-radius:14px;padding:28px 32px;background:linear-gradient(120deg,#0f4c5c,#2a9d8f 55%,#e9c46a);color:#fff;font-family:system-ui">
  <p style="margin:0 0 6px;font-size:13px">Opening weekend</p>
  <h1 style="margin:0 0 6px;font-size:28px">The bakery on Mill Street is open</h1>
  <p style="margin:0 0 18px">Fresh bread from 7:00, and coffee for everybody who stops by.</p>
  <button style="border:0;border-radius:8px;padding:10px 18px;background:#fff;color:#0f4c5c;font-weight:600">See the menu</button>
</div>`;

/** Ordinary blocks, as an employee would write them. Sample data. */
export const SAMPLES = {
  banner: { lang: "html", code: BANNER },
  svg: { lang: "svg", code: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 120" width="320" height="120">\n  <rect width="320" height="120" rx="18" fill="#17324d"/>\n  <circle cx="62" cy="60" r="30" fill="#e9a03b"/>\n  <path d="M44 66q18 16 36 0" stroke="#17324d" stroke-width="5" fill="none"/>\n  <text x="110" y="70" font-family="Segoe UI" font-size="30" font-weight="700" fill="#fff">Mill Street</text>\n</svg>` },
  picture: { lang: "html", code: `<h2>Our team</h2>\n<img src="https://example.com/team.jpg" alt="The team in front of the shop" width="360" height="160">\n<p>Five people, one oven.</p>\n<script>console.log("hello")</script>` },
  long: { lang: "html", code: `<h1>Price list</h1>\n${Array.from({ length: 40 }, (_, i) => `<p>Loaf number ${i + 1}: ${(3 + i * 0.1).toFixed(2)} EUR</p>`).join("\n")}` },
  app: { lang: "html", code: `<div id="root"></div>\n<script>document.getElementById("root").textContent = "hi"</script>` },
  tall: { lang: "html", code: `<style>.hero{min-height:100vh;display:grid;place-items:center;background:#e8eef7}</style><div class="hero"><h1>Full screen page</h1></div>` },
  spin: { lang: "html", code: `<style>@keyframes s{to{transform:rotate(360deg)}}@keyframes in{from{opacity:0}to{opacity:1}}.s{width:60px;height:60px;background:#357;animation:s .2s linear infinite}.in{opacity:0;animation:in 2s 5s forwards}</style><div class="s"></div><p class="in">Faded in</p>` },
};

/** Blocks made to keep the computer busy. */
export const HEAVY = [
  { name: "wide-grid", lang: "html", code: `<p>grid</p><div style="display:grid;grid-template:repeat(9999999,1px)/repeat(9999999,1px)"><i style="grid-area:9999999/9999999">x</i></div>` },
  { name: "blur", lang: "html", code: `<p>blur</p>${Array.from({ length: 400 }, () => `<div style="position:absolute;inset:0;backdrop-filter:blur(90px);filter:blur(80px)">x</div>`).join("")}` },
  { name: "style-digits", lang: "html", code: `<p>digits</p><style>${"1".repeat(58_000)}</style>` },
  { name: "style-address", lang: "html", code: `<p>address</p><style>a{background:url(${" ".repeat(58_000)}</style>` },
  { name: "style-open", lang: "html", code: `<p>open</p><div style="${"url(".repeat(14_000)}">x</div>` },
  { name: "nested", lang: "html", code: "<div>".repeat(5000) + "deep" },
  { name: "many", lang: "html", code: "<b>x</b>".repeat(7000) },
  { name: "tall", lang: "html", code: `<p>tall</p><div style="height:99999999px;background:linear-gradient(red,blue)"></div>` },
  { name: "svg-repeat", lang: "svg", code: `<svg viewBox="0 0 9 9"><g id="a0"><rect width="1" height="1"/></g>${Array.from({ length: 24 }, (_, i) => `<g id="a${i + 1}">${`<use href="#a${i}"/>`.repeat(6)}</g>`).join("")}<use href="#a24"/></svg>` },
];

export const fenced = ({ lang, code }) => `\`\`\`${lang}\n${code}\n\`\`\``;
