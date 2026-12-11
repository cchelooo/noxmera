// The web page behind a "Compartir enlace" link (/s/<token>): what the link
// installs and a button that opens it in Noxmera. Pure rendering, no storage.
// It follows the visitor's light/dark preference and language, and works
// without scripts; with them it adds search, the countdown and the names and
// icons Modrinth gives each project. Everything shown was written by the player
// who shares: escape it (`esc`) and keep only https links.
import {URLS} from './share-assets.mjs';

const REPOSITORY='https://github.com/cchelooo/noxmera',RELEASES=`${REPOSITORY}/releases/latest`;
const LOADERS={fabric:'Fabric',forge:'Forge',neoforge:'NeoForge',quilt:'Quilt'};
const CONTENT={mods:'mods',resourcepacks:'resourcepacks',shaderpacks:'shaders'};
// The launcher's list of CurseForge downloads, uploaded with the configuration.
export const CHECKER='config/missing_mods_checker.json';

const TEXT={
  es:{
    title:name=>`${name} en Noxmera`,by:owner=>`${owner} te comparte esta instancia`,open:'Abrir en Noxmera',download:'Descargar Noxmera',
    expires:'El enlace caduca en',expired:'El enlace ya caducó',hour:'h',minute:'min',soon:'menos de 1 min',
    mods:'Mods',resourcepacks:'Resource packs',shaders:'Shaders',settings:'Configuración',search:'Buscar',nothing:'Nada coincide con tu búsqueda.',
    files:count=>count===1?'1 archivo':`${count.toLocaleString('es')} archivos`,servers:'Lista de servidores',
    curseforge:'CurseForge',included:'Incluido',disabled:'Desactivado',total:'en total',
    stuckTitle:'¿No se abre?',stuck:'Copia el enlace y pégalo en Noxmera, en «Importar desde enlace».',copy:'Copiar enlace',copied:'Copiado',
    privacy:'Se instala como una copia aparte. No incluye mundos, cuentas ni capturas.',
    goneTitle:'Este enlace ya caducó',gone:'Los enlaces duran 2 horas. Pide a quien te lo envió que comparta la instancia otra vez.',
  },
  en:{
    title:name=>`${name} on Noxmera`,by:owner=>`${owner} is sharing this instance with you`,open:'Open in Noxmera',download:'Download Noxmera',
    expires:'This link expires in',expired:'This link has expired',hour:'h',minute:'min',soon:'less than 1 min',
    mods:'Mods',resourcepacks:'Resource packs',shaders:'Shaders',settings:'Settings',search:'Search',nothing:'Nothing matches your search.',
    files:count=>count===1?'1 file':`${count.toLocaleString('en')} files`,servers:'Server list',
    curseforge:'CurseForge',included:'Included',disabled:'Disabled',total:'in total',
    stuckTitle:'Doesn’t open?',stuck:'Copy the link and paste it in Noxmera, under “Import from link”.',copy:'Copy link',copied:'Copied',
    privacy:'It installs as a separate copy. Worlds, accounts and screenshots are not included.',
    goneTitle:'This link has expired',gone:'Links last 2 hours. Ask whoever sent it to share the instance again.',
  },
};

const esc=value=>String(value).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
// The first language of the visitor's list that the page speaks; English otherwise.
export function language(header) {
  return (header??'').split(',').map(part=>/^\s*(es|en)\b/i.exec(part)?.[1].toLowerCase()).find(Boolean)??'en';
}
export function size(bytes) {
  if(bytes<1024) return `${bytes} B`;
  if(bytes<1024*1024) return `${Math.round(bytes/1024)} KB`;
  const mb=bytes/1024/1024;return `${mb<10?mb.toFixed(1):Math.round(mb)} MB`;
}
// "sodium-fabric-0.8.15+mc1.21.1.jar" → "Sodium", until Modrinth gives the real name.
function title(file) {
  const base=file.replace(/\.disabled$/i,'').replace(/\.(jar|zip)$/i,'');
  const name=base.replace(/[-_+ .]*(?:\bv?\d+[.\d]|\bmc\d|[-_](?:fabric|forge|neoforge|quilt)\b|[[(]).*$/i,'')||base;
  return name.replace(/[-_]+/g,' ').replace(/([a-z])([A-Z])/g,'$1 $2').replace(/\b[a-z]/g,c=>c.toUpperCase()).trim();
}
const text=value=>typeof value==='string'?value.slice(0,256):'';
function project(url) {
  const match=/^https:\/\/cdn\.modrinth\.com\/data\/([A-Za-z0-9]{8})\//.exec(url??'');
  return match?.[1];
}

/** What the manifest installs, grouped the way people think of it. */
export function contents(manifest,manual=[]) {
  const groups={mods:[],resourcepacks:[],shaders:[]},folders=new Map();let bytes=0;
  for(const [list,source] of [[manifest.mods,'modrinth'],[manifest.files,'included']]) for(const entry of list) {
    if(entry.path===CHECKER) continue;
    bytes+=entry.size;
    const [root,...rest]=entry.path.split('/'),kind=CONTENT[root];
    if(kind && rest.length===1) {
      const file=rest[0];
      groups[kind].push({name:title(file),file,size:entry.size,project:source==='modrinth'?project(entry.url):undefined,
        tag:/\.disabled$/i.test(file)?'disabled':source==='included'?'included':undefined});
    } else {
      const folder=folders.get(root)??{name:root,count:0,size:0};
      folder.count++;folder.size+=entry.size;folders.set(root,folder);
    }
  }
  for(const mod of manual) {
    const file=text(mod?.pattern),name=text(mod?.displayName)||file;if(!name) continue;
    const group=groups[Object.hasOwn(CONTENT,mod.destination)?CONTENT[mod.destination]:'mods'];
    if(group.some(item=>item.file.toLowerCase()===file.toLowerCase())) continue;
    group.push({name,file,url:/^https:\/\//i.test(mod.url)?mod.url:undefined,tag:'curseforge'});
  }
  for(const list of Object.values(groups)) list.sort((a,b)=>a.name.localeCompare(b.name,'en',{sensitivity:'base',ignorePunctuation:true}));
  return {groups,folders:[...folders.values()].sort((a,b)=>b.count-a.count),bytes};
}

const STYLE=`
@font-face{font-family:"OpenMono Nerd";font-weight:400;src:url(${URLS.regular}) format("woff2");font-display:swap}
@font-face{font-family:"OpenMono Nerd";font-weight:700;src:url(${URLS.bold}) format("woff2");font-display:swap}
:root{color-scheme:light dark;--bg:#fafafa;--panel:#fff;--sunken:#f2f2f2;--line:#dedede;--text:#202020;--muted:#606060;--go:#147642;--go-top:#1b8a4f;--go-edge:#0d5730;--go-text:#fff;--warn:#875710;--key-top:#fff;--key-edge:#c9c9c9;--focus:#147642}
@media (prefers-color-scheme:dark){:root{--bg:#0b0b0b;--panel:#111;--sunken:#181818;--line:#262626;--text:#eee;--muted:#a0a0a0;--go:#57cf8c;--go-top:#74e6a6;--go-edge:#2f8a59;--go-text:#06170e;--warn:#e9bc72;--key-top:#1d1d1d;--key-edge:#000;--focus:#65dc99}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 "OpenMono Nerd",ui-monospace,"Cascadia Mono",Consolas,Menlo,monospace;font-variant-ligatures:none;-webkit-font-smoothing:antialiased}
a{color:inherit}h1,h2,p,ul{margin:0;padding:0}ul{list-style:none}
:focus-visible{outline:2px solid var(--focus);outline-offset:2px}
.mono{font-size:12px}
.nf{font-style:normal;color:var(--muted)}
.top{border-bottom:1px solid var(--line)}
.col{max-width:720px;margin:0 auto;padding:0 24px}
.top .col{display:flex;align-items:center;justify-content:space-between;height:56px}
.brand{display:flex;align-items:center;gap:10px}
.brand img{width:22px;height:22px}.brand svg{height:13px;width:auto;fill:currentColor}
.top a{text-decoration:none}.top a i{margin-left:6px}.top a:hover{text-decoration:underline;text-underline-offset:4px}.top a:hover i{color:inherit}
.rails{max-width:960px;margin:0 auto;border:solid var(--line);border-width:0 1px}
.hero{padding-top:72px;padding-bottom:56px}
.by{color:var(--muted)}
.name{display:flex;align-items:center;gap:20px;margin:10px 0 18px}
.name img{width:64px;height:64px;flex:none}
h1{font-size:clamp(28px,5.4vw,46px);line-height:1.1;font-weight:700;letter-spacing:-.05em;overflow-wrap:anywhere;text-wrap:balance}
.chips{display:flex;flex-wrap:wrap;gap:6px;font-size:12px}
.chips li{padding:4px 10px;background:var(--panel);border:1px solid var(--line);border-radius:3px}
.act{display:flex;flex-wrap:wrap;align-items:center;gap:12px;margin-top:32px}
.btn{display:inline-flex;align-items:center;justify-content:center;min-height:44px;padding:0 18px;font:inherit;font-weight:700;text-decoration:none;cursor:pointer;color:var(--text);background:linear-gradient(var(--key-top),var(--panel));border:1px solid var(--line);border-bottom-color:var(--key-edge);border-radius:4px;box-shadow:0 1px 0 var(--key-edge)}
.btn.go{color:var(--go-text);background:linear-gradient(var(--go-top),var(--go));border-color:var(--go-edge);box-shadow:0 1px 0 var(--go-edge)}
.btn:hover{filter:brightness(1.05)}.btn:active{transform:translateY(1px);box-shadow:none}
.left{margin-top:20px;font-size:13px;color:var(--muted)}.left b{color:var(--text);font-variant-numeric:tabular-nums}.left.late b{color:var(--warn)}
.panel{margin:0 -40px;background:var(--panel);border:1px solid var(--line)}
.bar{display:flex;border-bottom:1px solid var(--line);background:var(--sunken)}
.tabs{display:flex;flex:1;min-width:0;overflow-x:auto;scrollbar-width:none}
.tabs button{flex:none;padding:0 18px;min-height:48px;font:inherit;font-size:13px;color:var(--muted);background:none;border:0;border-right:1px solid var(--line);cursor:pointer;white-space:nowrap}
.tabs button:hover{color:var(--text)}
.tabs button[aria-selected=true]{color:var(--text);font-weight:700;background:var(--panel);box-shadow:0 1px 0 var(--panel)}
.tabs span{margin-left:6px;color:var(--muted);font-weight:400}
.tabs button:focus-visible{outline-offset:-2px}
.seek{display:flex;align-items:center;gap:10px;width:210px;padding:0 16px;border-left:1px solid var(--line);cursor:text}.seek .nf{font-size:18px;line-height:1}.seek:focus-within{outline:2px solid var(--focus);outline-offset:-2px}
.find{flex:1;min-width:0;padding:0;font:inherit;font-size:13px;color:var(--text);background:none;border:0;outline:0;appearance:none}
.find::placeholder{color:var(--muted);opacity:1}
.list{display:grid;grid-template-columns:1fr 1fr}
.row{display:flex;align-items:center;gap:12px;min-width:0;padding:10px 18px;border-bottom:1px solid var(--line);margin-bottom:-1px}
.list .row:nth-child(odd of :not([hidden])){border-right:1px solid var(--line)}
.ico{flex:none;display:grid;place-items:center;width:36px;height:36px;border-radius:4px;background:var(--sunken);color:var(--muted);font-weight:700;overflow:hidden}.ico .nf{font-size:24px;line-height:1;font-weight:400}
.ico img{width:100%;height:100%;object-fit:cover;display:block}
.txt{flex:1;min-width:0}.txt>*{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.txt b{font-weight:700}.txt b a{text-decoration:none}.txt b a:hover{text-decoration:underline;text-underline-offset:3px}
.txt small{color:var(--muted)}.end{flex:none;text-align:right;color:var(--muted)}.end span{display:block}.tag{font-size:12px;color:var(--warn)}
.none{padding:40px 18px;text-align:center;color:var(--muted)}
.help{display:flex;align-items:center;justify-content:space-between;gap:24px;padding:32px}
h2{font-size:14px;font-weight:700}.help p{margin:4px 0 0;color:var(--muted);font-size:13px}
.help .btn{flex:none;min-height:38px;font-size:13px}
.foot{border-top:1px solid var(--line);padding:20px 32px;color:var(--muted);font-size:12px}
.gone{padding-top:96px;padding-bottom:120px}.gone p{margin:14px 0 28px;color:var(--muted);max-width:46ch}
[hidden]{display:none!important}
@media (max-width:1060px){.panel{margin:0;border-width:1px 0}}
@media (max-width:700px){.rails{border-width:0}.hero{padding-top:40px;padding-bottom:40px}.name img{width:48px;height:48px}.name{gap:14px}.act .btn{flex:1 1 100%}.bar{flex-direction:column}.seek{width:100%;min-height:46px;padding:0 24px;border-left:0;border-top:1px solid var(--line)}.find{font-size:16px}.list{grid-template-columns:1fr}.list .row{border-right:0!important}.row{padding:10px 24px}.help{flex-direction:column;align-items:stretch;padding:28px 24px}.foot{padding:20px 24px}}
@media (prefers-reduced-motion:reduce){*{transition:none!important}.btn:active{transform:none}}
`;

// "Noxmera" in Press Start 2P, as outlines: the font's name is reserved, so a
// trimmed copy of it may not be served under that name.
const WORDMARK='<svg viewBox="0 -10 550 70" role="img" aria-label="Noxmera"><path d="M0 60V-10H20V0H30V10H40V20H50V-10H70V60H50V40H40V30H30V20H20V60ZM90 60V50H80V20H90V10H140V20H150V50H140V60ZM100 50H130V20H100ZM160 60V50H170V40H180V30H170V20H160V10H180V20H190V30H200V20H210V10H230V20H220V30H210V40H220V50H230V60H210V50H200V40H190V50H180V60ZM240 60V10H300V20H310V60H290V20H280V60H260V20H250V60ZM330 60V50H320V20H330V10H380V20H390V40H340V50H380V60ZM340 30H370V20H340ZM430 20H440V30H430V60H410V10H430ZM470 10V20H440V10ZM490 60V50H480V40H490V30H530V20H490V10H540V20H550V60ZM500 50H530V40H500Z"/></svg>';

function shell(lang,title,body,nonce,script='') {
  return `<!doctype html><html lang="${lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="robots" content="noindex"><meta name="color-scheme" content="light dark"><title>${esc(title)}</title><link rel="icon" type="image/png" href="${URLS.logo}"><style nonce="${nonce}">${STYLE}</style></head><body><header class="top"><div class="col"><span class="brand"><img src="${URLS.logo}" alt="">${WORDMARK}</span><a href="${REPOSITORY}">GitHub<i class="nf" aria-hidden="true">↗</i></a></div></header>${body}${script?`<script nonce="${nonce}">${script}</script>`:''}</body></html>`;
}
function row(item,t) {
  const name=item.url?`<a href="${esc(item.url)}" target="_blank" rel="noopener noreferrer">${esc(item.name)}</a>`:esc(item.name);
  return `<li class="row"${item.project?` data-p="${item.project}"`:''}><span class="ico" aria-hidden="true">${esc([...item.name][0]??'?')}</span><span class="txt"><b>${name}</b><small class="mono" title="${esc(item.file)}">${esc(item.file)}</small></span><span class="end">${item.tag?`<span class="tag">${t[item.tag]}</span>`:''}${item.size?`<span class="mono">${size(item.size)}</span>`:''}</span></li>`;
}
function folder(item,t) {
  const servers=item.name==='servers.dat';
  return `<li class="row"><span class="ico" aria-hidden="true"><i class="nf">${servers?'&#xf473;':'&#xf413;'}</i></span><span class="txt"><b>${servers?t.servers:esc(item.name)}</b><small>${t.files(item.count)}</small></span><span class="end mono">${size(item.size)}</span></li>`;
}

// Time left, as the page first shows it; the script below keeps it current.
function remaining(t,expires,now) {
  const minutes=Math.max(0,Math.floor((expires-now)/60));
  return minutes<1?t.soon:minutes<60?`${minutes} ${t.minute}`:`${Math.floor(minutes/60)} ${t.hour} ${minutes%60} ${t.minute}`;
}

// Runs in the visitor's browser. Text on purpose: the Worker bundler rewrites
// functions (it adds helper calls the browser does not have).
const CLIENT=String.raw`(function(t,expires,link){
  const $=s=>document.querySelector(s),$$=s=>[...document.querySelectorAll(s)];
  const tabs=$$('[role=tab]'),find=$('.find');
  const apply=()=>{
    if(!find) return;
    const query=find.value.trim().toLowerCase();
    const open=tabs.find(tab=>tab.getAttribute('aria-selected')==='true').dataset.k;
    for(const panel of $$('[role=tabpanel]')) {
      panel.hidden=panel.dataset.k!==open;let shown=0;
      for(const row of panel.querySelectorAll('.row')) { row.hidden=!!query&&!row.textContent.toLowerCase().includes(query);if(!row.hidden)shown++; }
      panel.querySelector('.none').hidden=shown>0;
    }
  };
  const select=tab=>{for(const other of tabs){const on=other===tab;other.setAttribute('aria-selected',on);other.tabIndex=on?0:-1;}apply();};
  tabs.forEach((tab,index)=>{
    tab.onclick=()=>select(tab);
    tab.onkeydown=event=>{const step={ArrowRight:1,ArrowLeft:-1}[event.key];if(!step)return;event.preventDefault();const next=tabs[(index+step+tabs.length)%tabs.length];select(next);next.focus();};
  });
  if(find) find.oninput=apply;
  const left=$('.left');
  const tick=()=>{
    const seconds=expires-Date.now()/1000,minutes=Math.floor(seconds/60);
    if(seconds<=0) { left.textContent=t.expired;left.classList.add('late');return; }
    left.querySelector('b').textContent=minutes<1?t.soon:minutes<60?minutes+' '+t.minute:Math.floor(minutes/60)+' '+t.hour+' '+minutes%60+' '+t.minute;
    left.classList.toggle('late',minutes<15);
    setTimeout(tick,15000);
  };
  tick();
  $('#copy').onclick=async event=>{const button=event.currentTarget;try{await navigator.clipboard.writeText(link);}catch{return;}button.textContent=t.copied;setTimeout(()=>button.textContent=t.copy,2000);};
  const rows=new Map();for(const row of $$('[data-p]')) rows.set(row.dataset.p,[...(rows.get(row.dataset.p)??[]),row]);
  const ids=[...rows.keys()],label=row=>row.querySelector('b').textContent;
  for(let i=0;i<ids.length;i+=100) fetch('https://api.modrinth.com/v2/projects?ids='+encodeURIComponent(JSON.stringify(ids.slice(i,i+100)))).then(r=>r.ok?r.json():[]).then(list=>{
    for(const project of list) for(const row of rows.get(project.id)??[]) {
      const anchor=document.createElement('a');anchor.textContent=project.title;anchor.href='https://modrinth.com/project/'+project.id;anchor.target='_blank';anchor.rel='noopener noreferrer';
      row.querySelector('b').replaceChildren(anchor);
      if(/^https:\/\/cdn\.modrinth\.com\//.test(project.icon_url??'')) { const image=new Image();image.alt='';image.onload=()=>row.querySelector('.ico').replaceChildren(image);image.src=project.icon_url; }
    }
    for(const box of $$('.list')) if(box.querySelector('[data-p]')) box.append(...[...box.children].sort((a,b)=>label(a).localeCompare(label(b),'en',{sensitivity:'base',ignorePunctuation:true})));
    apply();
  }).catch(()=>{});
})`;

export function sharePage({token,link,lang,name,owner,expires,now,manifest,manual=[],icon,nonce}) {
  const t=TEXT[lang],{groups,folders,bytes}=contents(manifest,manual);
  const loader=LOADERS[manifest.loader];
  const chips=[`Minecraft ${manifest.minecraft}`,loader&&`${loader} ${manifest.loader_version??''}`.trim(),`${size(bytes)} ${t.total}`].filter(Boolean);
  const sections=[...Object.entries(groups).map(([key,items])=>[key,items,item=>row(item,t),items.length]),
    ['settings',folders,item=>folder(item,t),folders.reduce((sum,item)=>sum+item.count,0)]].filter(([,items])=>items.length);
  const tabs=sections.map(([key,,,count],index)=>`<button role="tab" id="t-${key}" aria-controls="p-${key}" data-k="${key}" aria-selected="${index===0}" tabindex="${index===0?0:-1}">${t[key]}<span>${count.toLocaleString(lang)}</span></button>`).join('');
  const panels=sections.map(([key,items,draw],index)=>`<div role="tabpanel" id="p-${key}" aria-labelledby="t-${key}" data-k="${key}"${index?' hidden':''}><ul class="list">${items.map(draw).join('')}</ul><p class="none" hidden>${t.nothing}</p></div>`).join('');
  const body=`<main class="rails">
<section class="hero col"><p class="by">${esc(t.by(owner))}</p><div class="name"><img src="${esc(icon)}" alt=""><h1>${esc(name)}</h1></div>
<ul class="chips">${chips.map(chip=>`<li>${esc(chip)}</li>`).join('')}</ul>
<div class="act"><a class="btn go" href="noxmera://share/${token}">${t.open}</a><a class="btn" href="${RELEASES}">${t.download}</a></div>
<p class="left">${t.expires} <b>${remaining(t,expires,now)}</b></p></section>
${sections.length?`<section class="panel"><div class="bar"><div class="tabs" role="tablist">${tabs}</div><label class="seek"><i class="nf" aria-hidden="true">&#xf422;</i><input class="find" type="search" placeholder="${t.search}" aria-label="${t.search}"></label></div>${panels}</section>`:''}
<section class="help"><div><h2>${t.stuckTitle}</h2><p>${t.stuck}</p></div><button class="btn" id="copy">${t.copy}</button></section>
<footer class="foot">${t.privacy}</footer></main>`;
  const words=Object.fromEntries(['expired','hour','minute','soon','copy','copied'].map(key=>[key,t[key]]));
  const script=`${CLIENT}(${[words,expires,link].map(value=>JSON.stringify(value).replace(/</g,'\\u003c')).join(',')})`;
  return shell(lang,t.title(name),body,nonce,script);
}

export function expiredPage({lang,nonce}) {
  const t=TEXT[lang];
  return shell(lang,t.goneTitle,`<main class="rails"><section class="col gone"><h1>${t.goneTitle}</h1><p>${t.gone}</p><a class="btn" href="${RELEASES}">${t.download}</a></section></main>`,nonce);
}
