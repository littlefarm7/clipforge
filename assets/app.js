const $ = s => document.querySelector(s);
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
let CFG = null, MODELS = null, MACHINE = null, STATE = {projects: [], downloads: {}}, STRUCTS = [], MUSIC = [];

/* Corte rápido, projetos e ajustes. As telas de canais ficam em studio.js. */
const DURS = [['Curtos', 15, 30], ['Médios', 30, 60], ['Longos', 60, 90]];
const ASPECTS = [['9:16','Vertical',9,16], ['1:1','Quadrado',12,12], ['16:9','Horizontal',16,9]];
const CROPS = [['face','Automático'], ['center','Centralizar'], ['blur','Vídeo inteiro']];
const FRAMINGS = [['auto','Automático','O ClipForge decide: segue quem fala, junta duas pessoas, divide a tela ou mostra o vídeo inteiro'], ['speaker','Seguir quem fala','Corta para a pessoa que está falando'], ['split','Tela dividida','Duas pessoas, uma em cima e outra embaixo'], ['center','Centralizar','Recorte fixo no meio da imagem'], ['fit','Vídeo inteiro','Mostra a imagem toda com fundo desfocado']];
const STYLES = [
  {id:'classic', name:'Clássico', font:'Anton', color:'#FFFFFF', hl:'#FFE000', upper:true},
  {id:'modern', name:'Moderno', font:'Poppins', color:'#FFFFFF', hl:'#B18CFF', upper:false},
  {id:'neon', name:'Neon', font:'Anton', color:'#FFFFFF', hl:'#3DFF8F', upper:true},
  {id:'pink', name:'Pop', font:'Poppins', color:'#FFFFFF', hl:'#FF5CA8', upper:true},
];
const SIZES = [['Pequeno',70],['Médio',90],['Grande',115]];
const POSITIONS = [['bottom','Embaixo'],['middle','No meio'],['top','Em cima']];
const WM_POSITIONS = [['top','Em cima'],['middle','No meio'],['bottom','Embaixo']];

/** Desenho de cada estrutura (celular em traço preto). */
const PHONE = (inner) => `<svg viewBox="0 0 64 112" xmlns="http://www.w3.org/2000/svg" fill="none" stroke="#000" stroke-width="2.5"><rect x="2" y="2" width="60" height="108" fill="#fff"/>${inner}</svg>`;
const PREVIEW = {
  classic: PHONE(`<circle cx="32" cy="42" r="13"/><path d="M14 96c2-16 34-16 36 0"/><rect x="12" y="76" width="40" height="8" fill="#000"/>`),
  turbo: PHONE(`<circle cx="32" cy="40" r="15"/><path d="M10 98c3-20 41-20 44 0"/><rect x="12" y="72" width="40" height="6" fill="#000"/><rect x="18" y="80" width="28" height="6" fill="#000"/><path d="M6 8l8 0M6 8l0 8M58 8l-8 0M58 8l0 8" stroke-width="2"/>`),
  conversa: PHONE(`<circle cx="32" cy="34" r="12"/><path d="M14 74c2-16 34-16 36 0"/><rect x="8" y="80" width="34" height="5" fill="#000"/><rect x="8" y="88" width="26" height="5" fill="#000"/><rect x="8" y="96" width="30" height="5" fill="#000"/>`),
  react_split: PHONE(`<rect x="2" y="2" width="60" height="36" fill="#fff"/><circle cx="32" cy="18" r="8"/><rect x="12" y="34" width="40" height="8" fill="#000"/><path d="M2 42h60" /><path d="M8 100l12-30 10 18 10-12 16 24" /><rect x="16" y="70" width="32" height="5" fill="#000"/>`),
  react_destaque: PHONE(`<rect x="8" y="12" width="48" height="30" fill="#fff"/><circle cx="32" cy="27" r="7"/><rect x="2" y="48" width="60" height="34" fill="#000"/><rect x="40" y="70" width="18" height="10" fill="#fff"/><rect x="14" y="90" width="36" height="8" fill="#000"/>`),
  cinema: PHONE(`<circle cx="40" cy="40" r="16"/><path d="M14 104c4-24 48-24 52 0"/><rect x="7" y="18" width="14" height="4" fill="#000"/><rect x="7" y="25" width="10" height="4" fill="#000"/><rect x="7" y="32" width="16" height="4" fill="#000"/><rect x="7" y="39" width="12" height="4" fill="#000"/>`),
  meme: PHONE(`<rect x="2" y="2" width="60" height="108" fill="#000"/><rect x="2" y="30" width="60" height="22" fill="#fff"/><rect x="8" y="35" width="48" height="4" fill="#000"/><rect x="12" y="43" width="40" height="4" fill="#000"/><rect x="2" y="54" width="60" height="32" fill="#fff"/><circle cx="32" cy="70" r="8"/>`),
  top: PHONE(`<rect x="12" y="8" width="40" height="7" fill="#000"/><text x="8" y="34" font-size="9" font-family="monospace" fill="#000" stroke="none">1.</text><rect x="18" y="28" width="26" height="5" fill="#000"/><text x="8" y="46" font-size="9" font-family="monospace" fill="#000" stroke="none">2.</text><rect x="18" y="40" width="20" height="5" fill="#000"/><text x="8" y="58" font-size="9" font-family="monospace" fill="#000" stroke="none">3.</text><circle cx="40" cy="80" r="12"/>`),
};
const SCOLOR = {};
const CTL = {
  cut_pauses: ['Cortar pausas', 'Uma fala emenda na outra, sem silêncio'],
  reactions: ['Planos de reação', 'Câmera em quem ri ou escuta durante falas longas'],
  emphasis_zoom: ['Zoom de ênfase', 'Zoom alternado nos cortes e aproximação nas frases fortes'],
  speaker_colors: ['Cor por pessoa', 'Cada pessoa tem a sua cor de legenda'],
  censor: ['Censurar palavrões', 'Escreve com números: c4r4lh0, p0rr4'],
  title: ['Título na tela', 'Usa o título do clipe escolhido pela IA'],
  grade: ['Cor de cinema', 'Mais contraste, cantos escuros e nitidez'],
  captions: ['Legendas da fala', 'Mostra o que está sendo dito'],
  sfx: ['Efeitos sonoros', 'Whoosh sutil nos zooms e nas transições'],
};

function toast(msg, ms=3500){ const t=$('#toast'); t.textContent=msg; t.classList.add('on'); clearTimeout(t._h); t._h=setTimeout(()=>t.classList.remove('on'), ms); }
async function api(path, opts={}){
  const o = {...opts};
  if (o.body && !(o.body instanceof FormData)) { o.headers={'content-type':'application/json'}; o.body=JSON.stringify(o.body); }
  const r = await fetch(path, o);
  const j = await r.json().catch(()=>({}));
  if (!r.ok) throw new Error(j.error || ('Erro '+r.status));
  return j;
}
const fmt = t => { t=Math.max(0,t||0); const m=Math.floor(t/60), s=(t%60); return m+':'+(s<10?'0':'')+s.toFixed(1); };
const parseT = v => { v=String(v).trim(); if(v.includes(':')) return v.split(':').reduce((a,p)=>a*60+parseFloat(p||0),0); return parseFloat(v); };
const gb = mb => (mb/1000).toFixed(1).replace('.',',')+' GB';
let saveTimer = null;
function setCfg(patch){ Object.assign(CFG, patch); clearTimeout(saveTimer); saveTimer = setTimeout(()=>api('/api/config',{method:'POST',body:CFG}).catch(e=>toast(e.message)), 250); renderAll(); }

// ---------- Situação ----------
function installed(kind, file){ return !!MODELS && MODELS[kind].some(m=>m.installed && m.file===file); }
function activeDownloads(){ return Object.values(STATE.downloads||{}).filter(d=>!d.done); }
function configured(){
  if (!CFG || !MODELS) return true;
  // A transcrição no computador é baixada sozinha no primeiro vídeo
  const stt = CFG.stt_provider==='api' ? !!CFG.stt_api_key : true;
  const ai = !['api','local'].includes(CFG.llm_provider) || (CFG.llm_provider==='api' ? !!CFG.llm_api_key || /localhost|127\.0\.0\.1/.test(CFG.llm_api_base) : (!!CFG.tier || installed('llm', CFG.llm_local_model)));
  return stt && ai;
}
function modeOf(){ return ({api:'online'})[CFG.llm_provider] || CFG.llm_provider || 'none'; }
function tierInfo(id){ return MACHINE?.tiers.find(t=>t.id===id); }

// ---------- Modelo de IA em uso ----------
function llmInfo(file){ return MODELS?.llm.find(m=>m.file===file); }
function aiLabel(){
  if (!CFG) return '';
  const p = CFG.llm_provider;
  if (p==='none') return 'Sem IA';
  if (p==='opencode') return 'Grátis na nuvem';
  if (p==='claude') return 'Claude (assinatura) · '+CFG.claude_model;
  if (p==='opencode-go') return 'OpenCode Go · '+(CFG.go_model||'escolha um modelo');
  if (p==='ollama') return 'Ollama · '+(CFG.ollama_model||'escolha um modelo');
  if (p==='api') return (CFG.llm_api_model||'IA online')+' · internet';
  const m = llmInfo(CFG.llm_local_model);
  return m ? m.name.replace(/ \(Q4_K_M\)/,'').replace(' Instruct','') : CFG.llm_local_model;
}
function dlPct(kind, file){ const d=(STATE.downloads||{})[kind+'/'+file] || (MODELS?.downloads||{})[kind+'/'+file]; return d && !d.done ? (d.total?Math.round(d.downloaded/d.total*100):0) : null; }
async function useModel(file){
  const m = llmInfo(file); if (!m) return;
  setCfg({llm_provider:'local', llm_local_model:file});
  if (!m.installed && m.id) { await api('/api/models/download',{method:'POST',body:{kind:'llm',id:m.id}}).catch(e=>toast(e.message)); toast(`Baixando ${m.name}. O app espera o download terminar.`, 6000); poll(); }
  else toast(`Agora a IA é: ${aiLabel()}`);
}

async function useWhisper(file){
  const m = MODELS.whisper.find(x=>x.file===file);
  setCfg({stt_provider:'local', whisper_model:file});
  if (m && !m.installed && m.id) { await api('/api/models/download',{method:'POST',body:{kind:'whisper',id:m.id}}).catch(e=>toast(e.message)); poll(); }
}
function renderStatus(){
  const dls = activeDownloads(), ok = configured();
  $('#welcome').style.display = ok ? 'none' : '';
  const prep = $('#preparing');
  const failed = Object.values(STATE.downloads||{}).filter(d=>d.done && d.error && !installed(d.kind, d.file));
  prep.style.display = ok && (dls.length || failed.length) ? '' : 'none';
  if (dls.length){
    const tot = dls.reduce((a,d)=>a+(d.total||0),0), got = dls.reduce((a,d)=>a+d.downloaded,0), p = tot?got/tot*100:0;
    $('#prep-title').textContent='Baixando a inteligência artificial'; $('#prep-fill').style.width = p.toFixed(0)+'%'; $('#prep-pct').textContent = p.toFixed(0)+'%';
    $('#prep-sub').textContent = `${gb(got/1e6)} de ${gb(tot/1e6)}. Só acontece uma vez. Você já pode colar um link.`;
  } else if (failed.length){
    $('#prep-title').textContent='O download não terminou'; $('#prep-fill').style.width='0'; $('#prep-pct').textContent='';
    $('#prep-sub').innerHTML = 'Verifique a internet. <button class="small" onclick="retryDownloads()">Tentar de novo</button>';
  }
}
async function retryDownloads(){
  for (const d of Object.values(STATE.downloads||{}).filter(d=>d.done && d.error)) await api('/api/models/download',{method:'POST',body:{kind:d.kind,id:(MODELS[d.kind].find(x=>x.file===d.file)||{id:'vision-gemma4-e4b'}).id}}).catch(()=>{});
  toast('Baixando de novo'); poll();
}

// ---------- Boas-vindas ----------
function tierCards(el, selected, onPick){
  const rec = MACHINE?.recommended;
  el.innerHTML = (MACHINE?.tiers||[]).map(t=>`<div class="tier ${t.id===selected?'on':''}" onclick="${onPick}('${t.id}')">
    ${t.id===rec?'<span class="tag inv badge-rec">Ideal para o seu PC</span>':''}
    <b>${esc(t.name)}</b><div class="s">${esc(t.desc)}</div><div class="z">Download único de ${gb(t.size_mb)} · ${t.min_ram_gb} GB de memória ou mais</div></div>`).join('');
}
function renderWelcome(){
  if (!MACHINE) return;
  const t = tierInfo(MACHINE.recommended);
  $('#reco-title').textContent = `Recomendado para você: ${t.name}`;
  $('#reco-sub').textContent = (MACHINE.ram_gb ? `Este computador tem ${String(MACHINE.ram_gb).replace('.',',')} GB de memória e ${MACHINE.machine.cores} núcleos. ` : '') + `Baixa ${gb(t.size_mb)} uma única vez e depois funciona sem internet.`;
  tierCards($('#tiers-welcome'), null, 'setupLocal');
}
function togglePanel(id){ ['p-tiers','p-online'].forEach(p=>$('#'+p).style.display = p===id && $('#'+p).style.display==='none' ? '' : 'none'); }
async function setup(body, msg){ try { await api('/api/setup',{method:'POST',body}); await refresh(); toast(msg, 5000); } catch(e){ toast(e.message); } }
function setupLocal(tier){ setup({mode:'local', tier: typeof tier==='string' ? tier : undefined}, 'Tudo certo! Os arquivos estão sendo baixados. Você já pode colar um link.'); }
function setupNone(){ setup({mode:'none'}, 'Pronto! Os cortes serão escolhidos automaticamente.'); }

// ---------- Opções rápidas ----------
function quickSet(p){ setCfg(p); }
function bump(d){ setCfg({max_clips: Math.min(30, Math.max(1, (CFG.max_clips||6)+d))}); }
function chips(el, items, isOn, fn){ el.innerHTML = items.map((it,i)=>`<button class="${isOn(it)?'on':''}" onclick="${fn}(${i})">${it.html}</button>`).join(''); }
function renderQuick(){
  const st = CFG.structure || 'classic';
  $('#q-count').textContent = CFG.max_clips;
  $('#q-count-t').textContent = st==='top' ? 'Quantas listas' : 'Quantos clipes';
  chips($('#q-dur'), DURS.map(([l,a,b])=>({html:`${l} ${a}–${b}s`,a,b})), d=>d.a===CFG.min_len && d.b===CFG.max_len, 'setDur');
  chips($('#q-aspect'), ASPECTS.map(([v,l,w,h])=>({v,html:`<span class="ar" style="width:${w}px;height:${h}px"></span> ${l}`})), x=>x.v===CFG.aspect, 'setAspect');
  chips($('#q-crop'), CROPS.map(([v,l])=>({v,html:l})), x=>x.v===CFG.crop_mode, 'setCrop');
  $('#q-dir').checked = !!CFG.director; $('#q-hook').checked = !!CFG.hook_title;
  $('#q-subs').checked = !!CFG.subtitles; $('#q-subs-t').textContent = CFG.subtitles ? 'Ligadas' : 'Desligadas';
  // Enquadramento e legendas gerais só valem no Clássico; meme e lista têm duração própria
  $('#o-crop').style.display = st==='classic' ? '' : 'none';
  $('#o-subs').style.display = st==='classic' ? '' : 'none';
  $('#o-dur').style.display = (st==='meme'||st==='top') ? 'none' : '';
}
function setDur(i){ setCfg({min_len:DURS[i][1], max_len:DURS[i][2]}); }
function setAspect(i){ setCfg({aspect:ASPECTS[i][0]}); }
function setCrop(i){ setCfg({crop_mode:CROPS[i][0]}); }

// ---------- Estruturas ----------
const structInfo = id => STRUCTS.find(s=>s.info.id===id);
function optsOf(id){ return {...(structInfo(id)?.opts || {}), ...((CFG.styles||{})[id] || {})}; }
function renderStructs(){
  if (!STRUCTS.length) return;
  const cur = CFG.structure || 'classic';
  $('#structs').innerHTML = STRUCTS.map((s,i)=>`<button class="sc ${s.info.id===cur?'on':''}" style="--c:#222" onclick="pickStruct('${s.info.id}')">
    <div class="pv">${PREVIEW[s.info.id]||''}${s.info.id===cur?'<span class="pick">✓ Escolhida</span>':''}</div>
    <div class="bd"><div class="nm"><span>${esc(s.info.name)}</span></div><div class="tl">${esc(s.info.tagline)}</div></div></button>`).join('');
  renderDetail();
}
function renderDetail(){
  const id = CFG.structure || 'classic', s = structInfo(id); if (!s) return;
  const o = optsOf(id), c = s.info.controls;
  const toggles = c.filter(k=>CTL[k]).map(k=>`<div class="ctl"><div class="lb"><b>${CTL[k][0]}</b><span>${CTL[k][1]}</span></div>
      <label class="sw"><input type="checkbox" ${o[k]?'checked':''} onchange="setStyle('${id}',{${k}:this.checked})"><i></i><span></span></label></div>`).join('');
  const texts = [
    c.includes('name_tag') ? `<div class="ctl"><div class="lb"><b>Nome embaixo da webcam</b><span>Opcional (ex.: o nome do streamer)</span></div><input type="text" value="${esc(o.name_tag||'')}" placeholder="Nome" onchange="setStyle('${id}',{name_tag:this.value})"></div>` : '',
    c.includes('list_title') ? `<div class="ctl"><div class="lb"><b>Título da lista</b><span>Vazio = "Melhores momentos"</span></div><input type="text" value="${esc(o.list_title||'')}" placeholder="Melhores momentos de…" onchange="setStyle('${id}',{list_title:this.value})"></div>` : '',
    c.includes('items') ? `<div class="ctl"><div class="lb"><b>Momentos por lista</b><span>De 2 a 8</span></div><div class="stepper"><button onclick="setStyle('${id}',{items:Math.max(2,${o.items||4}-1)})">−</button><b>${o.items||4}</b><button onclick="setStyle('${id}',{items:Math.min(8,${o.items||4}+1)})">+</button></div></div>` : '',
  ].join('');
  let music = '';
  if (c.includes('music')){
    const opts = ['<option value="">Sem música</option>'].concat(MUSIC.map(m=>`<option value="${esc(m.name)}" ${m.name===o.music?'selected':''}>${esc(m.name)}</option>`));
    if (o.music && !MUSIC.some(m=>m.name===o.music)) opts.push(`<option value="${esc(o.music)}" selected>${esc(o.music)} (não encontrada)</option>`);
    music = `<div class="music"><div class="lb" style="margin-bottom:8px"><b style="font-size:13px;text-transform:uppercase">Música de fundo</b><div class="hint" style="margin:2px 0 0">Abaixa sozinha quando alguém fala.</div></div>
      <div class="row"><select onchange="setStyle('${id}',{music:this.value})">${opts.join('')}</select>
      <button class="small" onclick="previewMusic('${esc(o.music||'')}')" ${o.music?'':'disabled'}>▶ Ouvir</button>
      <button class="small" onclick="$('#music-file')._for='${id}';$('#music-file').click()">＋ Enviar</button></div>
      <div class="row" style="margin-top:10px"><span style="font-size:11px;font-weight:700;text-transform:uppercase">Volume</span><input type="range" min="0.05" max="0.6" step="0.01" value="${o.music_volume||0.2}" onchange="setStyle('${id}',{music_volume:Number(this.value)})" ${o.music?'':'disabled'}><span style="font-size:12px;min-width:38px">${Math.round((o.music_volume||0.2)*100)}%</span></div></div>`;
  }
  const none = !c.length ? `<div class="hint">Este estilo usa o enquadramento, as legendas e a duração escolhidos acima e em Ajustes.</div>` : '';
  $('#detail').innerHTML = `<div class="left"><span class="tag inv">${esc(s.info.best_for)}</span><h3 style="margin-top:12px">${esc(s.info.name)}</h3><div class="hint" style="margin-top:4px">${esc(s.info.tagline)}</div>
      <ol>${s.info.steps.map(x=>`<li>${esc(x)}</li>`).join('')}</ol></div>
    <div><span class="tag">Opções</span><div style="margin-top:8px">${toggles}${texts}${music}${none}</div></div>`;
}
function pickStruct(id){ setCfg({structure:id}); }
function setStyle(id, patch){
  const styles = {...(CFG.styles||{})};
  styles[id] = {...optsOf(id), ...patch};
  setCfg({styles});
}
function previewMusic(name){
  const a = $('#music-preview');
  if (!name) return;
  if (!a.paused && a.dataset.n===name){ a.pause(); return; }
  a.src = '/music/'+encodeURIComponent(name); a.dataset.n=name; a.currentTime=0; a.play().catch(()=>toast('Não foi possível tocar a música.'));
}
async function loadMusic(){ try { MUSIC = (await api('/api/music')).music; } catch(e){ MUSIC = []; } renderMusicLib(); }
function renderMusicLib(){
  const el = $('#music-lib'); if (!el) return;
  el.innerHTML = MUSIC.length ? MUSIC.map(m=>`<div class="model"><div class="grow">${esc(m.name)} <span class="hint">· ${(m.size/1e6).toFixed(1).replace('.',',')} MB</span></div>
    <button class="small" onclick="previewMusic('${esc(m.name)}')">▶</button><button class="small ghost danger" onclick="delMusic('${esc(m.name)}')">Remover</button></div>`).join('')
    : '<div class="hint">Nenhuma música ainda.</div>';
}
function uploadMusic(f){
  if (!f) return;
  const target = $('#music-file')._for; $('#music-file')._for = null;
  const fd = new FormData(); fd.append('file', f);
  toast('Enviando música…', 8000);
  api('/api/music', {method:'POST', body:fd}).then(async r=>{
    $('#music-file').value=''; await loadMusic();
    if (target) setStyle(target, {music:r.name}); else renderDetail();
    toast('Música adicionada!');
  }).catch(e=>toast(e.message));
}
async function delMusic(name){ if(!confirm('Remover '+name+'?')) return; await api('/api/music/delete',{method:'POST',body:{name}}).catch(e=>toast(e.message)); await loadMusic(); renderDetail(); }

// ---------- Projetos ----------
function srcTab(t){
  $('#tab-link').classList.toggle('on', t==='link'); $('#tab-file').classList.toggle('on', t==='file');
  $('#src-link').style.display = t==='link'?'':'none'; $('#src-file').style.display = t==='file'?'':'none';
}
function guard(){ if (!configured()){ toast('Primeiro escolha como o ClipForge vai trabalhar (Modelos de IA).'); location.hash='#/modelos'; return false; } return true; }
async function submitUrl(){
  if (!guard()) return;
  const url = $('#url').value.trim(); if(!url) return toast('Cole o link de um vídeo.');
  if (!/^https?:\/\//i.test(url)) return toast('Isso não parece um link. Ele deve começar com https://');
  try { await api('/api/projects', {method:'POST', body:{url, structure: CFG.structure}}); $('#url').value=''; toast('Começamos! Acompanhe logo abaixo.'); await poll(); $('#projects').scrollIntoView({behavior:'smooth',block:'start'}); }
  catch(e){ toast(e.message); }
}
function upload(f){
  if(!f || !guard()) return;
  const fd = new FormData(); fd.append('structure', CFG.structure || ''); fd.append('file', f);
  const xhr = new XMLHttpRequest(); const bar=$('#upbar'); bar.style.display='block';
  xhr.upload.onprogress = e => { if(e.lengthComputable) bar.firstElementChild.style.width=(e.loaded/e.total*100)+'%'; };
  xhr.onload = () => { bar.style.display='none'; $('#file').value=''; if(xhr.status>=300){ try{toast(JSON.parse(xhr.responseText).error)}catch{toast('Não foi possível enviar o arquivo.')} } else toast('Vídeo enviado! Acompanhe logo abaixo.'); poll(); };
  xhr.onerror = () => { bar.style.display='none'; toast('Não foi possível enviar o arquivo.'); };
  xhr.open('POST','/api/upload'); xhr.send(fd);
}
document.addEventListener('paste', e=>{
  const t = (e.clipboardData||window.clipboardData)?.getData('text')||'';
  if (/^https?:\/\//i.test(t.trim()) && !['INPUT','TEXTAREA'].includes(document.activeElement?.tagName) && !$('#v-quick').hidden){ e.preventDefault(); srcTab('link'); $('#url').value = t.trim(); $('#url').focus(); toast('Link colado. Aperte Enter para cortar.'); }
});
async function pasteLink(){
  try { const t = (await navigator.clipboard.readText()).trim(); if (t){ $('#url').value = t; $('#url').focus(); } else toast('A área de transferência está vazia.'); }
  catch(e){ $('#url').focus(); toast('Cole com Ctrl+V.'); }
}
const drop = $('#drop');
['dragenter','dragover'].forEach(ev=>drop.addEventListener(ev, e=>{e.preventDefault(); drop.classList.add('over');}));
['dragleave','drop'].forEach(ev=>drop.addEventListener(ev, e=>{e.preventDefault(); drop.classList.remove('over');}));
drop.addEventListener('drop', e=>upload(e.dataTransfer.files[0]));

async function act(id, what){
  if (what==='delete' && !confirm('Apagar este vídeo e todos os clipes dele?')) return;
  try { await api(`/api/projects/${id}/${what}`, {method:'POST'}); poll(); } catch(e){ toast(e.message); }
}
function downloadAll(id){
  const p = STATE.projects.find(x=>x.id===id); if (!p) return;
  const done = p.clips.filter(c=>c.status==='done').sort((a,b)=>b.score-a.score);
  done.forEach((c,i)=>setTimeout(()=>{ const a=document.createElement('a'); a.href=`/files/${id}/${c.name}.mp4?v=${c.rev}`; a.download=fileName(c)+'.mp4'; document.body.appendChild(a); a.click(); a.remove(); }, i*700));
  toast(`Baixando ${done.length} clipes…`);
}
const fileName = c => (c.title||c.name).replace(/[\\/:*?"<>|]/g,'').slice(0,60) || c.name;
function aspectClass(){ const a=CFG?.aspect; return a==='1:1'?'r11':a==='4:5'?'r45':a==='16:9'?'r169':''; }
const FLOW = [['1','Baixar'], ['2','Ouvir'], ['3','Escolher'], ['4','Editar']];
function stepOf(p){
  const s = p.stage||'';
  if (/Gerando|Renderizando/.test(s)) return 3;
  if (/Analisando|Carregando modelo|Conectando|Buscando|Trechos|inteligência/.test(s)) return 2;
  if (/Transcrevendo|Extraindo|transcrição/.test(s)) return 1;
  if (/Baixando|Juntando|baixador|login/.test(s)) return 0;
  return p.clips.length ? 3 : 0;
}
const FUN = [
  ['Pegando o vídeo…','Chegando o material bruto…'],
  ['Ouvindo cada palavra…','Anotando quem falou o quê…','Marcando o tempo de cada palavra…'],
  ['Procurando ganchos fortes…','Caçando as melhores piadas…','Separando o que prende do que enrola…','Pensando como um editor…'],
  ['Cortando as pausas…','Colocando zoom na hora certa…','Pintando as legendas…','Acertando o volume…'],
];
function funLine(k){ const a = FUN[k]||FUN[3]; return a[Math.floor(Date.now()/3500)%a.length]; }
const STATUS = {review:'Para revisar', queued:'Na fila', running:'Criando', done:'Pronto', error:'Não deu certo', cancelled:'Cancelado'};
const structName = id => structInfo(id)?.info.name || (id ? id : 'Clássico');
const friendlyStage = s => (s||'').replace('Transcrevendo (whisper.cpp)','Ouvindo o vídeo').replace(/Transcrevendo via API.*/,'Ouvindo o vídeo').replace(/^Transcrevendo$/,'Ouvindo o vídeo').replace('Extraindo áudio','Preparando o áudio').replace(/Analisando com IA.*/,'A inteligência artificial está assistindo').replace(/Buscando mais trechos.*/,'Procurando mais momentos bons').replace('Carregando modelo de IA local','Ligando a inteligência artificial').replace('Conectando à IA','Conectando à inteligência artificial').replace(/Gerando clipe (\d+)\/(\d+)/,'Editando o clipe $1 de $2');

function clipHtml(p, c){
  const base = `/files/${p.id}/${c.name}`;
  let media;
  if (c.status==='done') media = `<video controls preload="none" playsinline poster="${base}.jpg?v=${c.rev}" src="${base}.mp4?v=${c.rev}" onmouseenter="hoverPlay(this,true)" onmouseleave="hoverPlay(this,false)"></video>`;
  else if (c.status==='rendering') media = `<div class="wait">Editando ${Math.round(c.progress*100)}%<div class="mini"><div style="width:${c.progress*100}%"></div></div></div>`;
  else if (c.status==='error') media = `<div class="wait">Não foi possível criar este clipe.<br>Clique em Ajustar e tente de novo.</div>`;
  else media = `<div class="wait">Na fila</div>`;
  const len = c.items && c.items.length ? c.items.reduce((a,m)=>a+(m.end-m.start),0) : c.end-c.start;
  return `<div class="clip ${aspectClass()}" data-k="${p.id}-${c.index}">
    <div class="media"><div class="pill l" title="Nota editorial da IA, não é previsão de views">${c.score}</div><div class="pill r">${len.toFixed(0)}s</div>${media}</div>
    <div class="ci">
      <div class="t">${esc(c.title)}</div>
      ${c.framing_desc && c.status==='done'?`<div class="r" title="Como o clipe foi editado">▣ ${esc(c.framing_desc)}</div>`:''}
      ${c.reason?`<div class="r">${esc(c.reason)}</div>`:''}
      ${qcBadge(c)}${credits(c)}
      <div class="acts">
        ${c.status==='done'?`<a class="btn small primary" href="${base}.mp4?v=${c.rev}" download="${esc(fileName(c))}.mp4">Baixar</a>`:''}
        <button class="small" onclick="openEditor('${p.id}',${c.index})">Ajustar</button>
        <button class="small" onclick="copyTitle('${p.id}',${c.index})" title="Copiar título">⧉</button>
      </div>
    </div></div>`;
}
function hoverPlay(v, on){
  if (on){ if (v.paused){ v.muted = true; v._hover = true; v.play().catch(()=>{}); } }
  else if (v._hover){ v.pause(); v._hover = false; }
}
function findClip(id, idx){ const p = STATE.projects.find(x=>x.id===id); return [p, p?.clips.find(c=>c.index===idx)]; }
function copyTitle(id, idx){ const [,c]=findClip(id,idx); navigator.clipboard?.writeText(c.title).then(()=>toast('Título copiado!')); }

const cards = new Map();
function renderProjects(){
  const root = $('#projects'); const list = STATE.projects.filter(p=>!p.channel);
  $('#count').textContent = list.length ? `${list.length} ${list.length>1?'vídeos':'vídeo'}` : '0';
  if (!list.length){ root.innerHTML = '<div class="panel empty"><b>Nenhum vídeo ainda</b>Cole um link acima para criar os primeiros clipes.</div>'; cards.clear(); return; }
  if (root.querySelector('.empty')) root.innerHTML='';
  const seen = new Set();
  list.forEach((p, i) => {
    seen.add(p.id);
    let el = cards.get(p.id);
    if (!el){
      el = document.createElement('div'); el.className='card proj';
      el.innerHTML = `<div class="ph"><div class="grow"><div class="pt"></div><div class="ps"></div></div><span class="tag sname"></span><span class="st"></span></div>
        <div class="prog"><div class="flow"></div><div class="bar" style="margin-top:14px"><div></div></div><div class="stage"></div></div>
        <div class="msgs"></div><div class="pacts"></div><div class="clips"></div>`;
      cards.set(p.id, el);
    }
    if (root.children[i] !== el) root.insertBefore(el, root.children[i] || null);
    el.querySelector('.pt').textContent = p.title || p.source;
    el.querySelector('.sname').textContent = structName(p.structure);
    const done = p.clips.filter(c=>c.status==='done').length;
    el.querySelector('.ps').textContent = [p.duration?`Vídeo de ${fmt(p.duration).replace(/\.\d$/,'')}`:'', done?`${done} ${done>1?'clipes':'clipe'}`:'', p.ai_model?`IA: ${p.ai_model}`:''].filter(Boolean).join(' · ');
    const st = el.querySelector('.st'); st.className='st '+p.status; st.innerHTML=`<span>${STATUS[p.status]||p.status}</span>`;
    const active = p.status==='running'||p.status==='queued';
    el.querySelector('.prog').style.display = active ? '' : 'none';
    if (active){
      const k = stepOf(p);
      el.querySelector('.flow').innerHTML = FLOW.map(([ic,n],j)=>`<div class="fs ${j<k?'ok':j===k?'on':''}"><i>${j<k?'✓':ic}</i>${n}</div>`).join('');
      el.querySelector('.bar>div').style.width = (p.progress*100).toFixed(1)+'%';
      el.querySelector('.stage').innerHTML = p.status==='queued' ? 'Aguardando o vídeo anterior terminar…' : `<b>${esc(friendlyStage(p.stage))}</b> · ${Math.round(p.progress*100)}% <span class="fun">${esc(funLine(k))}</span>`;
    }
    const msgs = el.querySelector('.msgs');
    const errTxt = (p.status==='error') ? (p.error||'') : (p.status==='cancelled' ? 'Você cancelou este vídeo.' : '');
    const noteTxt = !active && p.notice ? p.notice : '';
    const key = errTxt+'|'+noteTxt+'|'+(p.error_detail||'');
    if (msgs._k !== key){
      msgs._k = key;
      msgs.innerHTML = (errTxt ? `<div class="err">✕ ${esc(errTxt)}${p.error_detail?`<details><summary>Detalhes técnicos</summary><pre>${esc(p.error_detail)}</pre></details>`:''}</div>` : '') + (noteTxt ? `<div class="note">! ${esc(noteTxt)}</div>` : '');
      msgs.style.display = (errTxt||noteTxt) ? '' : 'none';
    }
    const acts = el.querySelector('.pacts'); const actsKey = p.status+done;
    if (acts._k !== actsKey){
      acts._k = actsKey;
      acts.innerHTML = (active ? `<button class="small" onclick="act('${p.id}','cancel')">■ Parar</button>` :
        (done>1?`<button class="small primary" onclick="downloadAll('${p.id}')">Baixar todos</button>`:'') +
        `<button class="small" onclick="act('${p.id}','retry')" title="Escolhe os momentos de novo">⟳ ${p.status==='done'?'Outros clipes':'Tentar de novo'}</button>`) +
        `<button class="small ghost" onclick="act('${p.id}','open')">Abrir pasta</button><span class="grow"></span>` +
        (active?'':`<button class="small ghost" onclick="act('${p.id}','retranscribe')" title="Ouve o vídeo de novo do zero">Ouvir de novo</button>`) +
        `<button class="small ghost danger" onclick="act('${p.id}','delete')">Apagar</button>`;
    }
    const sig = JSON.stringify(p.clips.map(c=>[c.status,c.rev,c.title,c.start,c.end,c.framing_desc,c.inspection?.at,c.status==='rendering'?Math.round(c.progress*20):0])) + aspectClass();
    const box = el.querySelector('.clips');
    if (box._s !== sig){
      box._s = sig;
      const old = new Map([...box.children].map(n => [n.dataset.k, n]));
      const nodes = [];
      p.clips.slice().sort((a,b)=>b.score-a.score).forEach(c => {
        const k = `${p.id}-${c.index}`; const s = JSON.stringify([c.status,c.rev,c.title,c.start,c.end,c.framing_desc,c.inspection?.at,c.status==='rendering'?Math.round(c.progress*20):0]);
        let n = old.get(k);
        if (!n || n._s !== s){ const t=document.createElement('div'); t.innerHTML=clipHtml(p,c); n=t.firstElementChild; n._s=s; }
        nodes.push(n);
      });
      box.replaceChildren(...nodes);
    }
  });
  for (const [id, el] of cards) if (!seen.has(id)){ el.remove(); cards.delete(id); }
}

// ---------- Ajustar clipe ----------
let EDIT = null;
function openEditor(id, idx){
  const [p, c] = findClip(id, idx); if (!c) return;
  if (p.status==='running'||p.status==='queued') return toast('Espere este vídeo terminar para ajustar os clipes.');
  EDIT = {id, idx, channel: p.channel, beats: c.beats||[], structure: c.structure || p.structure || 'classic', hasItems: !!(c.items && c.items.length)};
  $('#ed-title').value = c.title; $('#ed-start').value = fmt(c.start); $('#ed-end').value = fmt(c.end);
  $('#ed-ctx').value = c.context || '';
  EDIT.framing = c.framing || 'auto';
  $('#ed-items').innerHTML = (c.items||[]).map((m,i)=>`<div><b>${i+1}.</b> ${esc(m.label||'—')} <span class="muted">(${fmt(m.start)}–${fmt(m.end)})</span></div>`).join('');
  renderEditStruct(c);
  $('#ed-text').textContent = c.text || '';
  const v = $('#ed-video'), has = c.status==='done';
  v.src = has ? `/files/${id}/${c.name}.mp4?v=${c.rev}` : '';
  $('#ed-vbox').style.display = has ? '' : 'none'; $('#ed-box').style.gridTemplateColumns = has ? '' : '1fr';
  $('#ed-struct-box').style.display = p.channel ? 'none' : '';
  $('#ed-fx-box').style.display = EDIT.beats.length ? '' : 'none';
  const FX = {punch:'Zoom em', text:'Texto', ref:'Insert'};
  $('#ed-fx').innerHTML = EDIT.beats.map((b,i)=>`<label><input type="checkbox" checked data-t="${b.t}"><span>${fmt(b.t-c.start)} · ${FX[b.kind]||b.kind}: <b>${esc(b.text)}</b></span></label>`).join('');
  $('#ed-qc').innerHTML = qcList(c); $('#ed-replan').style.display = p.channel ? '' : 'none';
  edLen(); $('#editor').classList.add('on');
}
function renderEditStruct(c){
  const st = EDIT.structure;
  chips($('#ed-struct'), STRUCTS.map(s=>({v:s.info.id, html:esc(s.info.name)})), x=>x.v===st, 'pickEditStruct');
  $('#ed-struct-hint').textContent = structInfo(st)?.info.tagline || '';
  $('#ed-ctx-box').style.display = st==='meme' ? '' : 'none';
  $('#ed-framing-box').style.display = st==='classic' ? '' : 'none';
  const list = st==='top' && EDIT.hasItems;
  $('#ed-times').style.display = list ? 'none' : '';
  $('#ed-items-box').style.display = list ? '' : 'none';
  renderFraming(c);
}
function pickEditStruct(i){ EDIT.structure = STRUCTS[i].info.id; const [,c]=findClip(EDIT.id, EDIT.idx); renderEditStruct(c); }
function closeEditor(){ $('#editor').classList.remove('on'); $('#ed-video').pause(); }
function nudge(id, d){ const el=$('#'+id); el.value = fmt(Math.max(0, parseT(el.value)+d)); edLen(); }
function edLen(){ const d = parseT($('#ed-end').value)-parseT($('#ed-start').value); $('#ed-len').textContent = isFinite(d) ? `Duração: ${d.toFixed(1).replace('.',',')} segundos` : ''; }
['ed-start','ed-end'].forEach(i=>$('#'+i).addEventListener('input', edLen));
function renderFraming(c){
  chips($('#ed-framing'), FRAMINGS.map(([v,l])=>({v,html:l})), x=>x.v===EDIT.framing, 'pickFraming');
  const f = FRAMINGS.find(x=>x[0]===EDIT.framing);
  $('#ed-framing-hint').textContent = (f?f[2]:'') + (c && c.framing_desc && EDIT.framing==='auto' ? ` · Neste clipe: ${c.framing_desc}` : '');
}
function pickFraming(i){ EDIT.framing = FRAMINGS[i][0]; const [,c]=findClip(EDIT.id, EDIT.idx); renderFraming(c); }
async function saveEdit(replan){
  const off = [...document.querySelectorAll('#ed-fx input:not(:checked)')].map(x=>Number(x.dataset.t));
  const keep = EDIT.beats.map(b=>b.t).filter(t=>!off.includes(t));
  const body = {start:parseT($('#ed-start').value), end:parseT($('#ed-end').value), title:$('#ed-title').value, framing:EDIT.framing, structure:EDIT.channel?undefined:EDIT.structure, context:$('#ed-ctx').value, keep: off.length ? keep : undefined, replan: replan===true};
  try { await api(`/api/projects/${EDIT.id}/clips/${EDIT.idx}/render`, {method:'POST', body}); closeEditor(); toast('Gerando o clipe de novo'); poll(); }
  catch(e){ toast(e.message); }
}

// ---------- Ajustes ----------
function styleOf(){ return STYLES.find(s=>s.font===CFG.sub_font && s.hl.toLowerCase()===String(CFG.sub_highlight).toLowerCase() && !!s.upper===!!CFG.sub_uppercase)?.id; }
function renderSettings(){
  if ($('#v-config').hidden) return;
  const sty = styleOf();
  $('#styles').innerHTML = STYLES.map(s=>{
    const w = ['Isso','vai','mudar'].map((x,i)=>{ const t = s.upper?x.toUpperCase():x; return i===1?`<span style="color:${s.hl}">${t}</span>`:t; }).join(' ');
    return `<div class="sty ${s.id===sty?'on':''}" onclick="pickStyle('${s.id}')"><div class="pv" style="font-family:${s.font};color:${s.color}">${w}</div><div class="nm">${s.name}</div></div>`;
  }).join('');
  chips($('#s-pos'), POSITIONS.map(([v,l])=>({v,html:l})), x=>x.v===CFG.sub_position, 'pickPos');
  chips($('#s-size'), SIZES.map(([l,v])=>({v,html:l})), x=>Math.abs(x.v-CFG.sub_size)<8, 'pickSize');
  chips($('#s-wm-pos'), WM_POSITIONS.map(([v,l])=>({v,html:l})), x=>x.v===(CFG.watermark_position||'top'), 'pickWmPos');
  if (document.activeElement!==$('#s-wm')) $('#s-wm').value = CFG.watermark||'';
  chips($('#s-quality'), [['1080','Máxima nitidez (60 fps)'],['720','Mais rápida']].map(([v,l])=>({v,html:l})), x=>x.v===CFG.quality, 'pickQuality');
  $('#s-lang').value = CFG.language; if (document.activeElement!==$('#s-extra')) $('#s-extra').value = CFG.extra_prompt||'';
  const adv = {'a-stt':'stt_provider','a-stt-base':'stt_api_base','a-stt-model':'stt_api_model','a-stt-key':'stt_api_key','a-ctx':'llm_ctx','a-threads':'threads','a-min':'min_len','a-max':'max_len','a-ytdlp':'ytdlp_args'};
  for (const [id,f] of Object.entries(adv)) if (document.activeElement!==$('#'+id)) $('#'+id).value = CFG[f];
  $('#s-perm').value = CFG.agent_permission; renderKeys(); renderMusicLib();
}
function pickStyle(id){ const s=STYLES.find(x=>x.id===id); setCfg({sub_font:s.font, sub_color:s.color, sub_highlight:s.hl, sub_uppercase:s.upper, subtitles:true}); }
function pickPos(i){ setCfg({sub_position:POSITIONS[i][0]}); }
function pickWmPos(i){ setCfg({watermark_position:WM_POSITIONS[i][0]}); }
function pickSize(i){ setCfg({sub_size:SIZES[i][1]}); }
function pickQuality(i){ setCfg({quality:['1080','720'][i]}); }
async function loadSys(){
  try { const s = await api('/api/system');
    $('#sysinfo').innerHTML = [['Versão',s.version],['Memória',MACHINE?.ram_gb?MACHINE.ram_gb+' GB':'?'],['ffmpeg',s.ffmpeg],['yt-dlp',s.ytdlp],['whisper.cpp',s.whisper],['llama.cpp',s.llama],['AVX2',s.avx2?'sim':'não'],['Pasta de dados',s.data_dir]]
      .map(([a,b])=>`<div>${a}</div><div>${esc(b)}</div>`).join('');
  } catch(e){}
}
async function quit(){ if(!confirm('Fechar o ClipForge? Vídeos em andamento serão interrompidos.')) return; await api('/api/shutdown',{method:'POST'}).catch(()=>{}); document.body.innerHTML='<div class="empty" style="padding-top:20vh"><b>O ClipForge foi fechado</b>Pode fechar esta aba.</div>'; }

// ---------- Atualização ----------
function renderAll(){ if (!CFG) return; renderQuick(); renderWelcome(); renderStatus(); renderStructs(); renderSettings(); renderShell(); }
async function refreshModels(){ MODELS = await api('/api/models'); }
let pollTimer = null, lastStatus = null;
function announce(){
  const now = Object.fromEntries(STATE.projects.map(p=>[p.id, p.status]));
  if (lastStatus) for (const p of STATE.projects){
    const was = lastStatus[p.id]; if (!was || was===p.status) continue;
    if (p.status==='done') toast(`Pronto: ${p.clips.filter(c=>c.status==='done').length} clipes de "${p.title}"`, 6000);
    if (p.status==='review') toast(`Cortes prontos para revisar em "${p.title}"`, 6000);
  }
  lastStatus = now;
}
async function poll(){
  clearTimeout(pollTimer);
  try { [STATE, HOME] = await Promise.all([api('/api/state'), api('/api/home')]); if (activeDownloads().length || !MODELS) await refreshModels(); announce(); renderProjects(); renderStatus(); renderShell(); await onTick(); } catch(e){ console.warn(e); }
  const busy = STATE.projects.some(p=>['running','queued'].includes(p.status)) || activeDownloads().length || (HOME.tasks||[]).some(t=>['running','queued'].includes(t.status));
  pollTimer = setTimeout(poll, busy ? 1500 : 4000);
}
async function refresh(){
  [CFG, MACHINE] = await Promise.all([api('/api/config'), MACHINE ? Promise.resolve(MACHINE) : api('/api/machine')]);
  if (!CFG.styles) CFG.styles = {};
  STRUCTS = (await api('/api/structures')).structures;
  await loadMusic(); await refreshModels(); renderAll(); renderProjects();
}
