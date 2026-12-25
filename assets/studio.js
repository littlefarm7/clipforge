/* Telas do estúdio: início, canais, revisão, Skills, modelos, ferramentas e assistente. */
let HOME = {channels:[], tasks:[], totals:{when:[]}}, CH = null, SKILLS = null, TOOLS = null, ACC = null, CHAT = null, PERIOD = 30;
const post = (u, b) => api(u, {method:'POST', body: b||{}});
const doing = p => ['running','queued'].includes(p?.status);
const plural = (n, a, b) => `${n} ${n===1?a:b}`;
const secs = s => s>=3600 ? `${Math.floor(s/3600)}h ${Math.round(s%3600/60)}min` : s>=60 ? `${Math.round(s/60)} min` : `${Math.round(s)} s`;
const n1 = v => v==null ? '—' : Number(v).toLocaleString('pt-BR',{maximumFractionDigits:1});
const pct = v => v==null ? '—' : Math.round(v*100)+'%';
const ago = t => { const d = Math.max(0, (HOME.now||Date.now()/1000) - t); return d<60?'agora':d<3600?`há ${Math.floor(d/60)} min`:d<86400?`há ${Math.floor(d/3600)} h`:`há ${Math.floor(d/86400)} d`; };
async function run(f, ok){ try { const r = await f(); if (ok) toast(ok); await poll(); return r; } catch(e){ toast(e.message, 6500); } }

// ---------- Navegação ----------
const I = {
  home:'<path d="M3 11 12 3l9 8v10h-6v-6H9v6H3z"/>', ch:'<path d="M4 5h16v11H4zM8 20h8M12 16v4"/>', cut:'<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M8.5 7.5 20 18M8.5 16.5 20 6"/>',
  sk:'<path d="M9 4h6v4h5v6h-4v3a3 3 0 0 1-6 0v-3H4V8h5z"/>', ai:'<rect x="6" y="6" width="12" height="12"/><path d="M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4"/>',
  to:'<path d="m14 6 4-4 4 4-4 4zM14 10 4 20l-2-2L12 8z"/>', cf:'<circle cx="12" cy="12" r="3.5"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4M5 5l3 3M16 16l3 3M19 5l-3 3M8 16l-3 3"/>'};
const NAV = [['','Início','home'],['canais','Canais','ch'],['rapido','Corte rápido','cut'],['skills','Biblioteca de Skills','sk'],['modelos','Modelos de IA','ai'],['ferramentas','Ferramentas','to'],['config','Configurações','cf']];
const parts = () => location.hash.replace(/^#\/?/,'').split('/').map(decodeURIComponent);
let PAGE_KEY = '';
function setPage(html, key){ const el = $('#v-page'); if (el._h===html && PAGE_KEY===key) return false; el.innerHTML = html; el._h = html; PAGE_KEY = key; return true; }
async function go(){
  const [a='', b, c] = parts();
  $('#side').classList.remove('open');
  const on = a==='canal'||a==='projeto' ? 'canais' : a;
  $('#nav').innerHTML = NAV.map(([h,l,i])=>`<a href="#/${h}" class="${h===on?'on':''}" ${h===on?'aria-current="page"':''}><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">${I[i]}</svg>${l}</a>`).join('');
  $('#v-quick').hidden = a!=='rapido'; $('#v-config').hidden = a!=='config'; $('#v-page').hidden = a==='rapido'||a==='config';
  if (a!=='canal') CH = null;
  if (a==='canal') { try { CH = await api('/api/channels/'+b); } catch(e){ toast(e.message); location.hash='#/canais'; return; } }
  if (a==='skills') SKILLS = (await api('/api/skills')).skills;
  if (a==='config'){ renderSettings(); loadSys(); }
  $('#v-page')._h = null; draw(); window.scrollTo(0,0);
  if (a==='modelos') { ACC = ACC || null; api('/api/accounts').then(r=>{ ACC=r; draw(); }).catch(()=>{}); }
  if (a==='ferramentas') { TOOLS = null; draw(); api('/api/tools').then(r=>{ TOOLS=r; draw(); }).catch(e=>toast(e.message)); }
  await loadChat(true);
}
window.addEventListener('hashchange', go);
/** Não redesenha por cima de quem está digitando. */
const typing = () => { const e = document.activeElement; return !!e && $('#v-page').contains(e) && ['INPUT','TEXTAREA','SELECT'].includes(e.tagName) && e.type!=='checkbox'; };
function draw(){
  const [a='', b, c] = parts();
  const w = {canais:'Canais', rapido:'Corte rápido', skills:'Biblioteca de Skills', modelos:'Modelos de IA', ferramentas:'Ferramentas', config:'Configurações'}[a];
  const pj = a==='projeto' && STATE.projects.find(p=>p.id===b), chn = id => HOME.channels.find(c=>c.channel.id===id)?.channel.name || id;
  $('#where').innerHTML = a==='canal' ? `<a href="#/canais">Canais</a> / ${esc(CH?.channel.name)}` : pj ? `<a href="#/canal/${pj.channel}/projetos">${esc(chn(pj.channel))}</a> / ${esc(pj.title)}` : esc(w || 'Recorte. Aprenda. Produza.');
  if (typing()) return;
  if (a==='') vHome(); else if (a==='canais') vChannels(); else if (a==='canal') vChannel(c||'geral'); else if (a==='projeto') vProject(b);
  else if (a==='skills') vSkills(); else if (a==='modelos') vModels(); else if (a==='ferramentas') vTools();
}
function renderShell(){
  if (!CFG) return;
  const modes = [['claude','Claude (assinatura)'],['opencode-go','OpenCode Go'],['local','No computador'],['ollama','Ollama'],['api','Groq ou outra API'],['opencode','Grátis na nuvem'],['none','Sem IA']];
  const sel = $('#ai-mode'); if (document.activeElement!==sel) sel.innerHTML = modes.map(([v,l])=>`<option value="${v}" ${v===CFG.llm_provider?'selected':''}>${l}</option>`).join('');
  const bad = !configured() || (CFG.llm_provider==='opencode-go'&&!CFG.go_model) || (CFG.llm_provider==='ollama'&&!CFG.ollama_model);
  $('#ai-st').innerHTML = `<span class="dot ${CFG.llm_provider==='none'?'':bad?'y':'g'}"></span><span>${bad?'<a href="#/modelos">Falta configurar</a>':esc(aiLabel())}</span>`;
  const live = [...(HOME.tasks||[]).filter(doing).map(t=>`${t.label}: ${t.stage}`), ...STATE.projects.filter(doing).map(p=>`${p.title}: ${p.stage}`)];
  $('#live').innerHTML = live.length ? `<span class="dot live"></span><span style="max-width:46vw;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(live[0])}${live.length>1?` (+${live.length-1})`:''}</span>` : '';
}
async function useMode(v){
  if (v==='local') { setCfg({llm_provider:'local'}); if (!installed('llm', CFG.llm_local_model)) location.hash='#/modelos'; return; }
  setCfg({llm_provider:v});
  if (v==='claude'||v==='opencode-go'||v==='ollama'||(v==='api'&&!CFG.llm_api_key)) location.hash='#/modelos';
}
async function onTick(){
  const [a='', b] = parts();
  if (a==='canal' && b && (HOME.tasks.some(t=>t.channel===b && (doing(t) || HOME.now-t.updated<8)))) CH = await api('/api/channels/'+b);
  if (['','canais','canal','projeto'].includes(a)) draw();
  if (a==='modelos' && (activeDownloads().length || onTick.dl)){ onTick.dl = activeDownloads().length; if (!onTick.dl) MACHINE = await api('/api/machine'); draw(); }
  if (a==='ferramentas' && activeDownloads().length && !typing()){ TOOLS = await api('/api/tools'); draw(); }
  if (CHAT?.busy) await loadChat();
}

// ---------- Início ----------
const ART = `<svg class="art" viewBox="0 0 520 260" preserveAspectRatio="xMaxYMid slice" aria-hidden="true"><path d="M250 260 400 0h120v260z" fill="#f2141f"/><path d="M160 260 310 0h34L194 260z" fill="#3a0d11"/><g transform="rotate(-9 380 150)"><rect x="262" y="112" width="216" height="150" fill="#141416" stroke="#3d3d44" stroke-width="3"/><path d="M262 82h216v30H262z" fill="#ececee"/><path d="M262 112l28-30h32l-28 30zM326 112l28-30h32l-28 30zM390 112l28-30h32l-28 30zM454 112l24-26v26z" fill="#141416"/><g transform="rotate(-15 262 80)"><path d="M262 48h216v30H262z" fill="#ececee"/><path d="M262 48l28 30h32l-28-30zM326 48l28 30h32l-28-30zM390 48l28 30h32l-28-30zM454 48l24 26V48z" fill="#141416"/></g><path d="M345 150v74l62-37z" fill="#f2141f"/></g></svg>`;
function spark(when, w=66, h=24){
  const now = HOME.now||0, days = Array(14).fill(0); when.forEach(t=>{ const d = Math.floor((now-t)/86400); if (d>=0&&d<14) days[13-d]++; });
  const m = Math.max(1,...days); if (!when.length) return '';
  return `<svg viewBox="0 0 ${w} ${h}" aria-hidden="true"><polyline fill="none" stroke="#f2141f" stroke-width="2" points="${days.map((v,i)=>`${i/13*w},${h-2-v/m*(h-4)}`).join(' ')}"/></svg>`;
}
function chCard({channel:c, totals:t, refs}){
  return `<a class="ch" href="#/canal/${c.id}"><div class="hd"><div class="av">${esc(c.name.slice(0,2).toUpperCase())}</div><div class="grow"><b>${esc(c.name)}</b><span class="hint" style="margin:0">${esc(c.identity.niche||'Sem nicho definido')}</span></div></div>
    <div class="ft"><span>${t.clips ? `${plural(t.clips,'clipe','clipes')} · ${secs(t.seconds)}` : `${plural(refs,'referência','referências')}`}</span>${spark(t.when)}</div></a>`;
}
function newCard(){ return `<button class="ch new" onclick="newChannel()"><i>+</i>Criar canal</button>`; }
function pipelineOf(){
  const p = STATE.projects.find(doing) || STATE.projects.find(p=>p.status==='review') || STATE.projects[0];
  if (!p) return '<div class="empty"><b>Nenhuma produção ainda</b>Crie um canal ou faça um corte rápido.</div>';
  const s = p.stage||'', prod = /Gerando|Renderizando|Inspecionando/.test(s), plan = /Planejando|inserts/.test(s);
  const L = p.channel ? ['Preparar e ouvir o vídeo','Escolher os momentos','Revisão','Planejar a edição','Renderizar e inspecionar'] : ['Preparar e ouvir o vídeo','Escolher os momentos','Planejar a edição','Renderizar e inspecionar'];
  let k = p.status==='done' ? L.length : p.status==='review' ? 2 : prod ? L.length-1 : plan ? L.length-2 : /Entendendo|Avaliando|Analisando|Conectando|Carregando|Buscando|inteligência/.test(s) ? 1 : p.candidates.length && p.status!=='error' ? 3 : 0;
  const err = p.status==='error'||p.status==='cancelled';
  return `<a href="${p.channel?`#/projeto/${p.id}`:'#/rapido'}" style="text-decoration:none"><b>${esc(p.title)}</b></a>${err?`<p class="bad" style="font-size:14px;margin:6px 0">${esc(p.error||'Interrompido')}</p>`:''}
    <ol class="steps5" style="margin-top:14px">${L.map((l,i)=>`<li class="${i<k?'ok':i===k&&!err?'on':''}"><i>${i<k?'✓':''}</i><span>${l}</span><time>${i<k?'Concluído':i===k&&!err?(p.status==='review'?'Esperando você':`${Math.round((p.progress||0)*100)}%`):''}</time></li>`).join('')}</ol>`;
}
function stats(){
  const t = HOME.totals, now = HOME.now||0, day = 86400, all = PERIOD===0, len = all?0:PERIOD*day;
  const inP = t.when.filter(x=>all||x>now-len).length, before = all?0:t.when.filter(x=>x>now-2*len&&x<=now-len).length;
  const delta = before ? Math.round((inP-before)/before*100) : null;
  const n = all?30:PERIOD, d = Array(n).fill(0); t.when.forEach(x=>{ const i=Math.floor((now-x)/day); if(i>=0&&i<n) d[n-1-i]++; });
  const m = Math.max(1,...d), W=600,H=120, pt = d.map((v,i)=>[i/(n-1)*W, H-8-v/m*(H-24)]);
  return `<div class="nums"><div class="num"><b>${inP}</b><span>clipes prontos</span>${delta!=null?`<small class="${delta>=0?'ok':'bad'}">${delta>=0?'+':''}${delta}% sobre o período anterior</small>`:''}</div>
    <div class="num"><b>${secs(t.seconds)}</b><span>de vídeo pronto, no total</span></div>
    <div class="num"><b>${t.inspected?Math.round(t.passed/t.inspected*100)+'%':'—'}</b><span>passaram na inspeção${t.inspected?` (${t.passed} de ${t.inspected})`:''}</span></div></div>
    ${t.when.length?`<svg class="chart" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Clipes por dia"><path d="M0 ${H} ${pt.map(p=>`L${p[0]} ${p[1]}`).join(' ')} L${W} ${H}z" fill="#3a0d11"/><polyline fill="none" stroke="#f2141f" stroke-width="2.5" vector-effect="non-scaling-stroke" points="${pt.map(p=>p.join(',')).join(' ')}"/></svg><div class="hint" style="margin:2px 0 0">Clipes por dia, últimos ${n} dias</div>`:'<div class="hint mt">O gráfico aparece quando o primeiro clipe ficar pronto.</div>'}`;
}
function vHome(){
  const sk = (SKILLS||[]).slice(0,5);
  if (!SKILLS) api('/api/skills').then(r=>{ SKILLS=r.skills; draw(); });
  setPage(`<div class="cols"><div style="display:grid;gap:18px;min-width:0">
    <section class="cta">${ART}<h1>Transforme vídeos longos em <em>clipes que prendem</em></h1><p>O ClipForge estuda os canais que você admira, aprende o estilo e corta os seus vídeos do mesmo jeito.</p>
      <div class="row wrap">${HOME.channels.length?`<button class="primary big" onclick="newProject()">Criar novo projeto</button>`:`<button class="primary big" onclick="newChannel()">Criar o primeiro canal</button>`}<a class="btn big" href="#/rapido">Corte rápido</a></div></section>
    <section class="panel"><div class="ph1"><h2>Seus canais</h2><a href="#/canais">Ver todos</a></div><div class="pb chs">${HOME.channels.slice(0,5).map(chCard).join('')}${newCard()}</div></section>
    <div class="two"><section class="panel"><div class="ph1"><h2>Pipeline de produção</h2></div><div class="pb">${pipelineOf()}</div></section>
      <section class="panel"><div class="ph1"><h2>Estatísticas</h2><select aria-label="Período" style="width:auto;padding:5px 8px;font-size:13px" onchange="PERIOD=Number(this.value);this.blur();draw()">${[[7,'7 dias'],[30,'30 dias'],[90,'90 dias'],[0,'Desde o início']].map(([v,l])=>`<option value="${v}" ${v===PERIOD?'selected':''}>${l}</option>`).join('')}</select></div><div class="pb">${stats()}</div></section></div>
    ${HOME.tasks.length?`<section class="panel"><div class="ph1"><h2>Atividade</h2></div><div class="pb">${HOME.tasks.slice(0,8).map(taskRow).join('')}</div></section>`:''}
    </div><div style="display:grid;gap:18px;min-width:0"><section class="panel chat" id="chat"></section>
    <section class="panel"><div class="ph1"><h2>Skills</h2><a href="#/skills">Ver todas</a></div>${sk.map(s=>skillRow(s)).join('')||'<div class="pb hint">Carregando</div>'}</section></div></div>`, 'home') && drawChat();
}
function taskRow(t){
  const c = {done:'g',error:'r',running:'live',queued:'y'}[t.status]||'';
  return `<div class="act"><span class="dot ${c}"></span><div class="grow"><b>${esc(t.label)}</b><div class="hint" style="margin:0">${esc(t.error || (t.status==='done'?'Concluído':t.status==='cancelled'?'Cancelado':t.stage))}</div>${t.status==='running'?`<div class="bar" style="margin-top:6px"><div style="width:${t.progress*100}%"></div></div>`:''}</div>
    ${doing(t)?`<button class="small" onclick="run(()=>post('/api/tasks/${encodeURIComponent(t.id)}/cancel'),'Cancelado')">Parar</button>`:`<span class="hint" style="margin:0">${ago(t.updated)}</span>`}</div>`;
}

// ---------- Janela ----------
function dialog(title, body, foot){ $('#dlg-t').textContent=title; $('#dlg-b').innerHTML=body; $('#dlg-f').innerHTML=foot; $('#dialog').classList.add('on'); $('#dlg-b').querySelector('input,textarea,select')?.focus(); }
function closeDialog(){ $('#dialog').classList.remove('on'); }
document.addEventListener('keydown', e=>{ if (e.key==='Escape'){ closeDialog(); closeEditor(); } });

// ---------- Canais ----------
const FIELDS = [['niche','Nicho','Podcasts e entrevistas'],['audience','Público-alvo','Jovens que gostam de podcasts'],['language','Idioma','Português'],['platform','Plataforma principal','YouTube Shorts'],['content_type','Tipo de conteúdo','Humor, histórias e revelações'],['handle','@ da marca d\'água (opcional)','@podcuts']];
function idForm(i={}, name=''){
  return `<label class="l" for="f-name" style="margin-top:0">Nome</label><input id="f-name" value="${esc(name)}" placeholder="PodCuts" maxlength="80">
    <label class="l" for="f-description">Descrição</label><textarea id="f-description" rows="2" placeholder="Sobre o que é o canal">${esc(i.description)}</textarea>
    <div class="grid2">${FIELDS.map(([k,l,p])=>`<div><label class="l" for="f-${k}">${l}</label><input id="f-${k}" value="${esc(i[k])}" placeholder="${esc(p)}"></div>`).join('')}
    <div><label class="l" for="f-format">Formato</label><select id="f-format">${[['9:16','Vertical 9:16'],['1:1','Quadrado 1:1'],['4:5','Retrato 4:5'],['16:9','Horizontal 16:9']].map(([v,l])=>`<option value="${v}" ${v===i.format?'selected':''}>${l}</option>`).join('')}</select></div>
    <div><label class="l">Duração desejada em segundos (0 = a Skill decide)</label><div class="row"><input id="f-min_len" type="number" min="0" aria-label="Mínima" value="${i.min_len||0}"><span>a</span><input id="f-max_len" type="number" min="0" aria-label="Máxima" value="${i.max_len||0}"></div></div></div>
    <label class="l" for="f-visual">Identidade visual</label><textarea id="f-visual" rows="2" placeholder="Legendas dinâmicas, cortes rápidos, efeitos moderados">${esc(i.visual)}</textarea>`;
}
function readForm(){ const v = k => $('#f-'+k).value; const i = {description:v('description'), format:v('format'), visual:v('visual'), min_len:Number(v('min_len'))||0, max_len:Number(v('max_len'))||0}; FIELDS.forEach(([k])=>i[k]=v(k)); return {name:v('name'), identity:i}; }
function newChannel(){ dialog('Novo canal', idForm(), `<button onclick="closeDialog()">Cancelar</button><button class="primary" onclick="createChannel()">Criar canal</button>`); }
async function createChannel(){ const r = await run(()=>post('/api/channels', readForm()), 'Canal criado'); if (r){ closeDialog(); location.hash = `#/canal/${r.channel.id}/referencias`; } }
function vChannels(){ setPage(`<div class="title"><div class="grow"><h1>Canais</h1><p class="hint">Cada canal tem a própria identidade, referências, Skills e memória.</p></div></div><div class="chs">${HOME.channels.map(chCard).join('')}${newCard()}</div>`, 'canais'); }

const TABS = [['geral','Visão geral'],['identidade','Identidade'],['referencias','Referências'],['blueprints','Blueprints'],['skills','Skills'],['projetos','Projetos e cortes'],['historico','Histórico']];
function vChannel(tab){
  if (!CH) return;
  const c = CH.channel, body = ({geral:tGeral, identidade:tId, referencias:tRefs, blueprints:tBp, skills:tSkills, projetos:tProj, historico:tHist})[tab] || tGeral;
  const drawn = setPage(`<div class="title"><div class="av" style="width:56px;height:56px;font-size:22px">${esc(c.name.slice(0,2).toUpperCase())}</div><div class="grow"><h1>${esc(c.name)}</h1><p class="hint">${esc(c.identity.description||c.identity.niche||'')}</p></div><button class="primary" onclick="newProject('${c.id}')">Novo projeto</button></div>
    <nav class="tabs" aria-label="Seções do canal">${TABS.map(([k,l])=>`<a href="#/canal/${c.id}/${k}" class="${k===tab?'on':''}">${l}${k==='referencias'?` ${CH.references.length||''}`:''}</a>`).join('')}</nav>
    <div class="cols"><div style="display:grid;gap:16px;min-width:0">${body(c)}</div><section class="panel chat" id="chat"></section></div>`, 'canal'+tab);
  if (drawn) drawChat();
}
const chTasks = id => HOME.tasks.filter(t=>t.channel===id && (doing(t) || (t.status==='error' && HOME.now-t.updated<3600)));
const own = kind => CH.skills.find(s=>s.scope==='canal' && s.skill?.kind===kind);
const inUse = kind => { const id = CH.channel[kind+'_skill']; return CH.skills.find(s=>s.skill?.kind===kind && (id ? s.skill.id===id : s.skill.id===(kind==='editorial'?'corte-inteligente':'estilo-turbo'))); };
function tGeral(c){
  const refs = CH.references, ready = refs.filter(r=>r.measured).length, bp = CH.editorial&&CH.editing, sk = own('editorial')&&own('editing'), act = c.editorial_skill&&c.editing_skill, pr = STATE.projects.filter(p=>p.channel===c.id);
  const S = [[ready>0,`Estudar referências`,`${plural(ready,'estudada','estudadas')} de ${refs.length}. O ideal são 5 ou mais.`,`#/canal/${c.id}/referencias`],[bp,'Criar o molde','Os dois Blueprints e as Skills do canal.',`#/canal/${c.id}/blueprints`],[sk&&act,'Aprovar as Skills','Elas só entram em uso depois da sua aprovação.',`#/canal/${c.id}/skills`],[pr.some(p=>p.clips.some(x=>x.status==='done')),'Produzir','Adicione um vídeo longo e revise os cortes.',`#/canal/${c.id}/projetos`]];
  const k = S.findIndex(s=>!s[0]);
  return `${chTasks(c.id).length?`<section class="panel pb">${chTasks(c.id).map(taskRow).join('')}</section>`:''}
    <section class="panel"><div class="ph1"><h2>Do estudo ao clipe</h2></div><div class="pb"><ol class="steps5">${S.map((s,i)=>`<li class="${s[0]?'ok':i===k?'on':''}"><i>${s[0]?'✓':''}</i><span><a href="${s[3]}">${s[1]}</a><div class="hint" style="margin:0;font-weight:400">${s[2]}</div></span><time></time></li>`).join('')}</ol></div></section>
    <section class="panel"><div class="ph1"><h2>Molde em uso</h2><a href="#/canal/${c.id}/skills">Skills do canal</a></div>${['editorial','editing'].map(k=>skillRow(inUse(k), c.id)).join('')}</section>
    <section class="panel"><div class="ph1"><h2>Projetos recentes</h2><a href="#/canal/${c.id}/projetos">Ver todos</a></div>${projRows(pr.slice(0,4))}</section>
    <div class="row wrap"><button class="small" onclick="run(()=>post('/api/channels/${c.id}/open'))">Abrir a pasta do canal</button><button class="small ghost danger" onclick="archive('${c.id}')">Arquivar canal</button></div>`;
}
async function archive(id){ if (!confirm('Arquivar este canal? Os arquivos continuam na pasta e nada é apagado.')) return; if (await run(()=>post(`/api/channels/${id}/archive`,{archived:true}),'Canal arquivado')) location.hash='#/canais'; }
function tId(c){ return `<section class="card">${idForm(c.identity, c.name)}<div class="row mt"><button class="primary" onclick="saveId('${c.id}')">Salvar identidade</button></div></section>`; }
async function saveId(id){ document.activeElement?.blur(); const r = await run(()=>post('/api/channels/'+id, readForm()), 'Identidade salva'); if (r) CH = await api('/api/channels/'+id); }

function tRefs(c){
  const refs = CH.references, wait = refs.some(doing);
  return `<section class="card"><h3>Adicionar referências</h3><p class="hint">Cortes prontos do estilo que você quer aprender. Use vídeos que você tem direito de analisar.</p>
      <label class="l" for="ref-urls">Links, um por linha</label><textarea id="ref-urls" rows="3" placeholder="https://youtube.com/shorts/…"></textarea>
      <div class="row wrap mt"><button class="primary" onclick="addRefs('${c.id}')">Adicionar e estudar</button><button onclick="$('#ref-file').click()">Enviar arquivos</button><input id="ref-file" type="file" accept="video/*" multiple hidden onchange="uploadRefs('${c.id}',this.files)"></div></section>
    ${refs.map(r=>refCard(c.id,r)).join('') || '<div class="panel empty"><b>Nenhuma referência</b>Adicione 5 cortes do mesmo estilo para o molde ficar bom.</div>'}
    ${refs.some(r=>r.measured)?`<div class="row"><button class="primary big" onclick="makeMolde('${c.id}')">Criar o molde do canal</button>${wait?'<span class="hint">O molde começa quando o estudo terminar.</span>':''}</div>`:''}`;
}
async function addRefs(id){ const urls = $('#ref-urls').value.split('\n').map(s=>s.trim()).filter(Boolean); if (!urls.length) return toast('Cole pelo menos um link.'); if (await run(()=>post(`/api/channels/${id}/references`,{urls}),'O estudo começou')){ document.activeElement?.blur(); $('#ref-urls').value=''; CH=await api('/api/channels/'+id); draw(); } }
async function uploadRefs(id, files){ if (!files.length) return; const fd = new FormData(); [...files].forEach(f=>fd.append('file',f)); toast('Enviando',9000); if (await run(()=>api(`/api/channels/${id}/references/upload`,{method:'POST',body:fd}),'O estudo começou')){ CH=await api('/api/channels/'+id); draw(); } }
async function makeMolde(id){ if (await run(()=>post(`/api/channels/${id}/molde`),'O molde está na fila')) location.hash=`#/canal/${id}/geral`; }
const HOOK = {pergunta:'pergunta',afirmacao:'afirmação',historia:'história',numero:'número',piada:'piada',conflito:'conflito',revelacao:'revelação',outro:'outro'}, END = {conclusao:'conclusão',punchline:'punchline',risada:'risada',pergunta:'pergunta',corte_seco:'corte seco',chamada:'chamada',outro:'outro'};
function refCard(ch, r){
  const m = r.measured, s = r.study, v = r.seen, t = HOME.tasks.find(t=>t.id===`ref-${ch}-${r.id}`);
  return `<section class="card"><div class="ph"><div class="grow"><div class="pt" style="font-size:16px">${esc(r.title)}</div><div class="ps">${r.status==='done'?'Estudada':r.status==='error'?'Não deu certo':esc(t?.stage||'Na fila')}</div></div>
      ${doing(r)&&!t?'':`<button class="small" ${doing(t)?'disabled':''} onclick="run(async()=>{await post('/api/channels/${ch}/references/${r.id}/study');CH=await api('/api/channels/${ch}')},'Estudando de novo')">Estudar de novo</button>`}<button class="small ghost danger" onclick="delRef('${ch}','${r.id}')">Remover</button></div>
    ${doing(t)?`<div class="bar mt"><div style="width:${t.progress*100}%"></div></div>`:''}${r.error?`<div class="err mt">${esc(r.error)}</div>`:''}
    ${m?`<div class="src m">Medido pelo app</div><dl class="kv"><dt>Duração</dt><dd>${n1(m.duration)} s, ${esc(m.aspect)}, ${n1(m.fps)} quadros/s</dd><dt>Cortes</dt><dd>${n1(m.cuts_per_min)} por minuto, plano médio de ${n1(m.avg_shot)} s</dd><dt>Inserts</dt><dd>${m.overlays?.length?`${m.overlays.length} por cima da cena, em ${m.overlays.slice(0,6).map(t=>n1(t)+' s').join(', ')}`:'nenhum por cima da cena'}</dd><dt>Rosto</dt><dd>${m.face_w?`na tela em ${pct(m.face_time)} do tempo, ocupa ${pct(m.face_w)} da largura`:'não encontrado'}</dd><dt>Fala</dt><dd>${m.words_per_min?`${n1(m.words_per_min)} palavras por minuto, começa em ${n1(m.first_word)} s`:'não medida'}</dd><dt>Som</dt><dd>${m.lufs!=null?`${n1(m.lufs)} LUFS, ${pct(m.silence)} de silêncio`:'sem som'}</dd></dl>`:''}
    ${v?`<div class="src c">Visto em ${v.frames.length} quadros</div><dl class="kv">${(f=>`<dt>Legenda</dt><dd>${f.filter(x=>x.caption).length?`em ${f.filter(x=>x.caption).length} de ${f.length} quadros; ex.: "${esc(f.find(x=>x.caption).caption)}"`:'não vista'}</dd><dt>Título fixo</dt><dd>${esc(f.find(x=>x.title)?.title||'não visto')}</dd><dt>Inserts</dt><dd>${f.filter(x=>x.insert!=='none').map(x=>esc(x.insert_what||x.insert)).join('; ')||'não vistos'}</dd>`)(v.frames)}</dl>`:''}
    ${s?`<div class="src i">Interpretado pela IA</div><dl class="kv"><dt>Gancho</dt><dd>${HOOK[s.hook_type]||''}: "${esc(s.hook)}"</dd><dt>Narrativa</dt><dd>${esc(s.structure)}</dd><dt>Final</dt><dd>${END[s.ending]||''}</dd><dt>Por que funciona</dt><dd>${esc(s.why)}</dd></dl>`:''}
    ${r.gaps.length?`<div class="note mt">Não analisado: ${r.gaps.map(esc).join(' ')}</div>`:''}</section>`;
}
async function delRef(ch, r){ if (!confirm('Remover esta referência e o vídeo dela?')) return; await run(()=>post(`/api/channels/${ch}/references/${r}/delete`),'Referência removida'); CH=await api('/api/channels/'+ch); draw(); }

const list = (t, a) => a?.length ? `<h4 class="mt">${t}</h4><ul class="pl">${a.map(x=>`<li>${esc(x)}</li>`).join('')}</ul>` : '';
const st1 = v => v ? `${n1(v.mediana)} <span class="muted">(de ${n1(v.min)} a ${n1(v.max)}, em ${v.n})</span>` : '—';
function tBp(c){
  const a = CH.editorial, b = CH.editing, busy = HOME.tasks.find(t=>t.id==='molde-'+c.id && doing(t));
  const top = busy ? `<section class="panel pb">${taskRow(busy)}</section>` : '';
  if (!a||!b) return `${top}<div class="panel empty"><b>Ainda não há Blueprints</b>Estude as referências e crie o molde do canal.${CH.references.some(r=>r.measured)?`<div class="mt"><button class="primary" onclick="makeMolde('${c.id}')">Criar o molde do canal</button></div>`:''}</div>`;
  const i = a.interpretation||{}, m = a.measured, q = b.measured, o = b.observed, x = b.interpretation||{}, cnt = v => Object.entries(v||{}).sort((p,q)=>q[1]-p[1]).map(([k,n])=>`${esc(HOOK[k]||END[k]||k)} ${n}x`).join(', ')||'—';
  return `${top}<section class="card"><div class="row"><h2 class="grow">Editorial Blueprint</h2><span class="tag">v${a.version}</span></div><p class="hint">Como os momentos são escolhidos. ${plural(a.references.length,'referência','referências')}.</p>
      <div class="src m">Medido pelo app</div><dl class="kv"><dt>Duração (s)</dt><dd>${st1(m.duracao_s)}</dd><dt>Primeira palavra (s)</dt><dd>${st1(m.primeira_palavra_s)}</dd><dt>Palavras/min</dt><dd>${st1(m.palavras_por_min)}</dd></dl>
      <div class="src i">Interpretado pela IA</div><dl class="kv"><dt>Ganchos</dt><dd>${cnt(i.contagem?.ganchos)}</dd><dt>Finais</dt><dd>${cnt(i.contagem?.finais)}</dd><dt>Emoções</dt><dd>${cnt(i.contagem?.emocoes)}</dd></dl>
      ${list('Princípios',i.principles)}${list('Narrativa',i.narrative)}${list('Como terminar',i.endings)}${list('Nunca escolher',i.exclusions)}</section>
    <section class="card"><div class="row"><h2 class="grow">Editing Blueprint</h2><span class="tag">v${b.version}</span></div><p class="hint">A identidade visual e sonora da edição.</p>
      <div class="src m">Medido pelo app</div><dl class="kv"><dt>Cortes/min</dt><dd>${st1(q.cortes_por_min)}</dd><dt>Plano médio (s)</dt><dd>${st1(q.plano_medio_s)}</dd><dt>Zooms secos/min</dt><dd>${st1(q.aproximacoes_por_min)}</dd><dt>Inserts por cima/min</dt><dd>${st1(q.inserts_por_min)}</dd><dt>Volume (LUFS)</dt><dd>${st1(q.volume_lufs)}</dd></dl>
      ${o?`<div class="src c">Contado em ${o.quadros} quadros vistos</div><dl class="kv"><dt>Legenda</dt><dd>em ${pct(o.legenda.presente)} dos quadros, ${({top:'em cima',middle:'no meio',bottom:'embaixo'})[o.legenda.posicao]||'—'}, ${n1(o.legenda.palavras)} palavras, ${o.legenda.maiusculas>=.5?'maiúsculas':'minúsculas'}</dd><dt>Título na abertura</dt><dd>em ${pct(o.titulo_no_inicio)} das referências</dd><dt>Inserts</dt><dd>por cima em ${pct(o.insert_por_cima)} e em tela cheia em ${pct(o.insert_tela_cheia)} dos quadros</dd></dl>`:''}
      ${x.summary?`<div class="src i">Interpretado pela IA</div><p>${esc(x.summary)}</p>${list('Orientações',x.instructions)}`:''}</section>
    <section class="card"><h3>O que não foi analisado</h3>${list('',b.gaps)}</section>
    <div class="row wrap"><button onclick="makeMolde('${c.id}')">Refazer com as referências atuais</button><a class="btn primary" href="#/canal/${c.id}/skills">Revisar as Skills</a></div>`;
}

// ---------- Skills ----------
const KIND = {editorial:'Seleção', editing:'Edição'};
function skillRow(s, ch){
  if (!s) return ''; if (!s.skill) return `<div class="srow"><div class="grow"><b>${esc(s.id)}</b><span class="d bad">${esc(s.error)}</span></div></div>`;
  return `<a class="srow" href="${s.scope==='canal'?`#/canal/${s.channel}/skills`:'#/skills'}"><div class="grow"><b>${esc(s.skill.name)}</b><span class="d">${esc(s.skill.description)}</span></div><span class="tag ${s.scope==='canal'?'v':'g'}">${s.scope==='canal'?`Canal · v${s.skill.version}`:'Global'}</span></a>`;
}
const PL = {min_len:'Duração mínima (s)',max_len:'Duração máxima (s)',weights:'Pesos da nota (0 a 10)',min_score:'Nota mínima',principles:'Princípios',hooks:'Ganchos',narrative:'Narrativa',context_rule:'Contexto',endings:'Finais',exclusions:'Nunca escolher',structure:'Estrutura do motor',aspect:'Formato',cut_pauses:'Cortar pausas',reactions:'Planos de reação',emphasis_zoom:'Zoom de ênfase',speaker_colors:'Cor por pessoa',censor:'Censurar palavrões',sfx:'Efeitos sonoros',hook_title:'Título na abertura',captions:'Legenda do canal',position:'Posição',words:'Palavras por vez',uppercase:'Maiúsculas',color:'Cor',highlight:'Cor de destaque',font:'Fonte',size:'Tamanho',punch_per_min:'Zooms por minuto (teto)',text_per_min:'Textos por minuto (teto)',inserts:'Inserts',enabled:'Usar inserts',mode:'Como aparecem',per_min:'Inserts por minuto (teto)',dur:'Duração (s)',video:'Aceitar vídeos',free_only:'Só com licença livre',top:'Topo da imagem (0 a 1)',height:'Altura da imagem (0 a 1; 0 = cartão com moldura)',lufs:'Volume (LUFS)',face_width:'Largura do rosto na tela (0 a 1)',cuts_per_min:'Cortes por minuto das referências',instructions:'Orientações para o diretor',gancho:'Gancho',clareza:'Clareza',autonomia:'Autonomia',retencao:'Retenção',emocao:'Emoção',humor:'Humor',originalidade:'Originalidade',conclusao:'Conclusão',adequacao:'Adequação ao canal'};
const OPT = {mode:[['overlay','Por cima da cena'],['fullscreen','Tela cheia'],['both','Os dois']],position:[['top','Em cima'],['middle','No meio'],['bottom','Embaixo']],font:[['Anton','Anton'],['Poppins','Poppins'],['Archivo Black','Archivo Black']],aspect:[['9:16','9:16'],['1:1','1:1'],['4:5','4:5'],['16:9','16:9']]};
function pForm(v, path=''){
  return Object.entries(v).map(([k,x])=>{ const p = path?path+'.'+k:k, l = PL[k]||k;
    const o = k==='structure' ? STRUCTS.filter(s=>!['top','meme','classic'].includes(s.info.id)).map(s=>[s.info.id,s.info.name]) : OPT[k];
    if (x===null) return '';
    if (typeof x==='boolean') return `<label class="row" style="padding:7px 0"><input type="checkbox" data-p="${p}" ${x?'checked':''}>${l}</label>`;
    if (Array.isArray(x)) return `<div style="grid-column:1/-1"><label class="l">${l} (um por linha)</label><textarea rows="${Math.max(2,Math.min(8,x.length+1))}" data-p="${p}" data-a="1">${esc(x.join('\n'))}</textarea></div>`;
    if (typeof x==='object') return `<fieldset style="grid-column:1/-1;border:1px solid var(--line);border-radius:6px;margin:14px 0 0"><legend style="padding:0 6px;font-weight:600">${l}</legend><div class="grid2">${pForm(x,p)}</div></fieldset>`;
    if (o) return `<div><label class="l">${l}</label><select data-p="${p}">${o.map(([a,b])=>`<option value="${a}" ${a===x?'selected':''}>${b}</option>`).join('')}</select></div>`;
    return `<div><label class="l">${l}</label><input data-p="${p}" ${typeof x==='number'?'type="number" step="any" data-n="1"':k==='color'||k==='highlight'?'type="color" style="height:42px;padding:4px"':''} value="${esc(x)}"></div>`; }).join('');
}
function editSkill(ch, id){
  const s = CH.skills.find(s=>s.scope==='canal'&&s.skill?.id===id).skill; editSkill.s = s;
  dialog(`Editar ${s.name}`, `<p class="hint" style="margin:0">Salvar cria uma versão nova. A atual continua guardada.</p><div class="grid2" id="sk-form">${pForm(s.params)}</div>`, `<button onclick="closeDialog()">Cancelar</button><button class="primary" onclick="saveSkill('${ch}')">Salvar versão nova</button>`);
}
async function saveSkill(ch){
  const s = editSkill.s, p = structuredClone(s.params);
  $('#sk-form').querySelectorAll('[data-p]').forEach(e=>{ const k = e.dataset.p.split('.'), last = k.pop(), t = k.reduce((o,x)=>o[x],p); t[last] = e.type==='checkbox'?e.checked : e.dataset.a?e.value.split('\n').map(x=>x.trim()).filter(Boolean) : e.dataset.n?Number(e.value) : e.type==='color'?e.value.toUpperCase():e.value; });
  const r = await run(()=>post('/api/skills/act',{act:'save',channel:ch,id:s.id,version:s.version,params:{kind:s.kind,params:p}}),'Versão nova criada. Aprove para usar.');
  if (r){ closeDialog(); CH=await api('/api/channels/'+ch); draw(); }
}
async function skillAct(b, msg){ toast(b.act==='test'?'Testando. Com IA no computador pode levar alguns minutos.':'Aguarde', b.act==='test'?20000:1500); const r = await run(()=>post('/api/skills/act',b), msg); if (r&&b.channel){ CH=await api('/api/channels/'+b.channel); draw(); } return r; }
function tSkills(c){
  const card = kind => {
    const s = own(kind), use = inUse(kind);
    if (!s?.skill) return `<section class="card"><div class="row"><h2 class="grow">${KIND[kind]}</h2><span class="tag g">Global</span></div><p class="mt"><b>${esc(use?.skill?.name)}</b></p><p class="hint">${s?.error?esc(s.error):'Este canal ainda usa uma Skill global. Crie o molde para ter a do canal.'}</p></section>`;
    const vs = [...s.state.versions].reverse(), cur = s.state.active;
    return `<section class="card"><div class="row wrap"><h2 class="grow">${esc(s.skill.name)}</h2>${cur?`<span class="tag g">Em uso: v${cur}</span>`:'<span class="tag y">Esperando aprovação</span>'}</div><p class="hint">${esc(s.skill.description)}</p>
      <div class="acts"><button class="small" onclick="editSkill('${c.id}','${s.skill.id}')">Editar v${s.skill.version}</button><button class="small" onclick="run(async()=>{const r=await post('/api/channels/${c.id}/propose',{kind:'${kind}'});CH=await api('/api/channels/${c.id}');return r},'Proposta criada. Confira abaixo.')">Aprender com as minhas correções</button>${cur?`<button class="small" onclick="skillAct({act:'promote',channel:'${c.id}',id:'${s.skill.id}'},'Copiada para as globais')">Tornar global</button>`:''}</div>
      ${vs.map(v=>`<div class="act" style="align-items:flex-start"><div class="grow"><b>v${v.version}</b> <span class="tag ${v.status==='validada'?'g':'r'}">${v.status}</span><div class="hint" style="margin:3px 0 0">${esc(v.reason)} · ${ago(v.created)}</div>
        <div class="qc">${v.report.map(k=>`<div><span class="dot ${k.ok?'g':'r'}"></span><span>${esc(k.name)}</span><span class="muted">${esc(k.detail)}</span></div>`).join('')}</div></div>
        <div class="row wrap" style="justify-content:flex-end"><button class="small" onclick="skillAct({act:'test',channel:'${c.id}',id:'${s.skill.id}',version:${v.version}},'Teste concluído')">Testar</button>${v.version===cur?'':`<button class="small primary" ${v.status==='validada'?'':'disabled'} onclick="skillAct({act:'activate',channel:'${c.id}',id:'${s.skill.id}',version:${v.version}},'Em uso no canal')">${v.version<cur?'Restaurar':'Aprovar'}</button>`}</div></div>`).join('')}
      ${Object.keys(s.skill.basis||{}).length?`<details class="adv"><summary>De onde veio cada parâmetro</summary><dl class="kv">${Object.entries(s.skill.basis).map(([k,v])=>`<dt>${esc(PL[k]||k)}</dt><dd>${esc(v)}</dd>`).join('')}</dl></details>`:''}</section>`;
  };
  return card('editorial')+card('editing');
}
function vSkills(){
  if (!SKILLS) return setPage('<div class="empty">Carregando</div>','skills');
  const box = (t, l, h) => `<section class="panel"><div class="ph1"><h2>${t}</h2></div>${l.map(s=>skillRow(s)).join('')||`<div class="empty">${h}</div>`}</section>`;
  setPage(`<div class="title"><div><h1>Biblioteca de Skills</h1><p class="hint">Uma Skill guarda como escolher ou como editar: parâmetros que o motor executa, regras e exemplos.</p></div></div>
    ${box('Dos seus canais', SKILLS.filter(s=>s.scope==='canal'), '<b>Nenhuma Skill de canal</b>Elas nascem do estudo das referências.')}${box('Globais: seleção', SKILLS.filter(s=>s.scope==='global'&&s.skill?.kind==='editorial'),'')}${box('Globais: edição', SKILLS.filter(s=>s.scope==='global'&&s.skill?.kind==='editing'),'')}`,'skills');
}

// ---------- Projetos e revisão ----------
function projRows(l){ return l.length ? l.map(p=>`<a class="srow" href="#/projeto/${p.id}"><div class="grow"><b>${esc(p.title)}</b><span class="d">${doing(p)?`${esc(p.stage)} · ${Math.round(p.progress*100)}%`:`${plural(p.candidates.length,'corte sugerido','cortes sugeridos')} · ${plural(p.clips.filter(c=>c.status==='done').length,'clipe pronto','clipes prontos')}`}</span></div><span class="st ${p.status}">${STATUS[p.status]}</span></a>`).join('') : '<div class="empty"><b>Nenhum projeto</b>Adicione um vídeo longo para o agente procurar os cortes.</div>'; }
function tProj(c){ return `<section class="panel"><div class="ph1"><h2>Projetos</h2><button class="small primary" onclick="newProject('${c.id}')">Novo projeto</button></div>${projRows(STATE.projects.filter(p=>p.channel===c.id))}</section>`; }
function newProject(ch){
  const l = HOME.channels.map(c=>c.channel);
  dialog('Novo projeto', `<label class="l" for="np-ch" style="margin-top:0">Canal</label><select id="np-ch">${l.map(c=>`<option value="${c.id}" ${c.id===ch?'selected':''}>${esc(c.name)}</option>`).join('')}</select>
    <label class="l" for="np-url">Link do vídeo longo</label><input id="np-url" placeholder="https://youtube.com/watch?v=…"><label class="l" for="np-file">Ou um arquivo do computador</label><input id="np-file" type="file" accept="video/*,audio/*">
    <label class="l">Quantos cortes procurar</label><input id="np-n" type="number" min="1" max="30" value="${CFG.max_clips}"><div class="bar mt" id="np-bar" hidden><div></div></div>
    <p class="hint">O agente ouve o vídeo e sugere os cortes. Nada é renderizado antes da sua revisão.</p>`, `<button onclick="closeDialog()">Cancelar</button><button class="primary" id="np-go" onclick="startProject()">Procurar cortes</button>`);
}
async function startProject(){
  if (!guard()) return closeDialog();
  const channel = $('#np-ch').value, f = $('#np-file').files[0], url = $('#np-url').value.trim(), n = Math.min(30,Math.max(1,Number($('#np-n').value)||6));
  if (!f && !/^https?:\/\//i.test(url)) return toast('Cole um link ou escolha um arquivo.');
  if (n!==CFG.max_clips){ CFG.max_clips = n; await post('/api/config', CFG); }
  $('#np-go').disabled = true;
  const done = id => { closeDialog(); poll().then(()=>location.hash='#/projeto/'+id); };
  if (!f) { try { done((await post('/api/projects',{url,channel})).id); } catch(e){ toast(e.message); $('#np-go').disabled=false; } return; }
  const fd = new FormData(); fd.append('channel',channel); fd.append('file',f);
  const x = new XMLHttpRequest(); $('#np-bar').hidden=false;
  x.upload.onprogress = e => { if (e.lengthComputable) $('#np-bar').firstElementChild.style.width = e.loaded/e.total*100+'%'; };
  x.onload = () => { let r={}; try{ r=JSON.parse(x.responseText) }catch{} if (x.status>=300){ toast(r.error||'Não foi possível enviar.'); $('#np-go').disabled=false; } else done(r.id); };
  x.onerror = () => { toast('Não foi possível enviar.'); $('#np-go').disabled=false; };
  x.open('POST','/api/upload'); x.send(fd);
}
let SEL = null, OPEN = {};
function vProject(id){
  const p = STATE.projects.find(p=>p.id===id);
  if (!p) return setPage('<div class="panel empty"><b>Projeto não encontrado</b><a href="#/canais">Voltar aos canais</a></div>','p');
  const busy = doing(p), ok = p.candidates.filter(c=>c.decision==='approved'), made = new Set(p.clips.map(c=>(c.origin||[c.start,c.end]).map(t=>t.toFixed(1)).join(''))), todo = ok.filter(c=>!made.has(c.start.toFixed(1)+c.end.toFixed(1))).length;
  const key = 'p'+id;
  // O player fica fora do redesenho para não parar o vídeo
  if (PAGE_KEY!==key){ setPage(`<div id="pj-h"></div><div id="pj-c"></div><div class="revgrid" id="pj-r"><div class="screen"><video id="src-v" controls preload="metadata"></video><div id="src-t" class="say2">Escolha um corte para assistir ao trecho antes de aprovar.</div></div><div id="pj-l" style="display:grid;gap:12px"></div></div><div class="sticky" id="pj-b"></div>`, key); const s = STATE.sources?.[id]; if (s) $('#src-v').src = `/files/${id}/${encodeURIComponent(s)}`; $('#src-v').addEventListener('timeupdate', stopAt); SEL=null; }
  if (!$('#src-v').getAttribute('src') && STATE.sources?.[id]) $('#src-v').src = `/files/${id}/${encodeURIComponent(STATE.sources[id])}`;
  const put = (sel, h) => { const e=$(sel); if (e._h!==h){ e.innerHTML=h; e._h=h; } };
  put('#pj-h', `<div class="title"><div class="grow"><h1 style="font-size:23px">${esc(p.title)}</h1><p class="hint">${[p.duration?`Vídeo de ${secs(p.duration)}`:'', p.skills.join(', '), p.ai_model?'IA: '+p.ai_model:''].filter(Boolean).map(esc).join(' · ')}</p></div><span class="st ${p.status}">${STATUS[p.status]}</span>
      ${busy?`<button class="small" onclick="act('${id}','cancel')">Parar</button>`:`<button class="small" onclick="again('${id}')">Procurar cortes de novo</button>`}<button class="small ghost" onclick="act('${id}','open')">Abrir pasta</button><button class="small ghost danger" onclick="delProj('${id}','${p.channel}')">Apagar</button></div>
      ${busy?`<div class="panel pb mt"><b>${esc(p.stage)}</b> <span class="muted">${Math.round(p.progress*100)}%</span><div class="bar" style="margin-top:8px"><div style="width:${p.progress*100}%"></div></div></div>`:''}
      ${p.error&&!busy?`<div class="err mt">${esc(p.error)}${p.error_detail?`<details><summary>Detalhes técnicos</summary><pre>${esc(p.error_detail)}</pre></details>`:''}</div>`:''}${p.notice&&!busy?`<div class="note mt">${esc(p.notice)}</div>`:''}`);
  put('#pj-c', p.clips.length ? `<section class="panel"><div class="ph1"><h2>Clipes</h2>${p.clips.filter(c=>c.status==='done').length>1?`<button class="small" onclick="downloadAll('${id}')">Baixar todos</button>`:''}</div><div class="pb clips">${p.clips.map(c=>clipHtml(p,c)).join('')}</div></section>` : '');
  $('#pj-r').style.display = p.candidates.length ? '' : 'none';
  put('#pj-l', p.candidates.map(c=>candHtml(p,c,busy)).join(''));
  $('#pj-b').style.display = p.candidates.length ? '' : 'none';
  put('#pj-b', `<button class="primary big" ${todo&&!busy?'':'disabled'} onclick="run(()=>post('/api/projects/${id}/produce'),'Produção na fila')">Produzir ${todo?plural(todo,'corte aprovado','cortes aprovados'):'cortes aprovados'}</button><span class="hint" style="margin:0">${ok.length} aprovados, ${p.candidates.filter(c=>c.decision==='rejected').length} rejeitados, ${p.candidates.filter(c=>!c.decision).length} para decidir</span>`);
}
const CRIT = ['gancho','clareza','autonomia','retencao','emocao','humor','originalidade','conclusao','adequacao'];
function candHtml(p, c, busy){
  const open = OPEN[p.id+c.index];
  return `<article class="cand ${c.decision} ${SEL===c.index?'sel':''}"><div class="hd"><div class="score" title="Nota da IA com os pesos da Skill. Não é previsão de views.">${c.score||'—'}</div><div class="grow"><h3>${esc(c.title)}</h3>
      <div class="meta">${fmt(c.start)} a ${fmt(c.end)} · ${Math.round(c.end-c.start)} s${c.subject?' · '+esc(c.subject):''}${c.recommended?'':' · <span class="warnc">abaixo da seleção</span>'}</div></div></div>
    ${c.reason?`<p class="say2">${esc(c.reason)}</p>`:''}${c.problems.length?`<p class="say2 warnc">${c.problems.map(esc).join(' ')}</p>`:''}
    <details ${open?'open':''} ontoggle="OPEN['${p.id}${c.index}']=this.open"><summary class="hint" style="cursor:pointer">Notas, contexto e fala</summary>
      ${Object.keys(c.scores).length?`<div class="crit">${CRIT.filter(k=>k in c.scores).map(k=>`<div><span>${PL[k].split(' ')[0]}</span><i style="--v:${c.scores[k]*10}%"></i><b>${n1(c.scores[k])}</b></div>`).join('')}</div>`:''}
      <dl class="kv mt">${[['Gancho',c.hook],['Contexto',c.context],['Conclusão',c.conclusion],['Emoções',c.emotions.join(', ')],['Fala',c.text]].filter(x=>x[1]).map(([a,b])=>`<dt>${a}</dt><dd>${esc(b)}</dd>`).join('')}</dl></details>
    <div class="acts"><button class="small" onclick="play('${p.id}',${c.index})">Assistir</button><button class="small" ${busy?'disabled':''} onclick="adjust('${p.id}',${c.index})">Ajustar</button><span class="grow"></span>
      <button class="small no ${c.decision==='rejected'?'on':''}" ${busy?'disabled':''} onclick="reject('${p.id}',${c.index},'${c.decision}')">Rejeitar</button><button class="small yes ${c.decision==='approved'?'on':''}" ${busy?'disabled':''} onclick="decide('${p.id}',${c.index},{decision:'${c.decision==='approved'?'':'approved'}'})">${c.decision==='approved'?'Aprovado':'Aprovar'}</button></div></article>`;
}
const cand = (id,i) => STATE.projects.find(p=>p.id===id)?.candidates.find(c=>c.index===i);
let END_AT = Infinity;
function stopAt(e){ if (e.target.currentTime>=END_AT){ e.target.pause(); END_AT=Infinity; } }
function play(id,i,a,b){ const c=cand(id,i), v=$('#src-v'); SEL=i; END_AT=Infinity; v.currentTime=a??c.start; END_AT=b??c.end; v.play().catch(()=>toast('O navegador não toca este formato. O clipe pronto funciona normalmente.')); $('#src-t').innerHTML=`<b>${esc(c.title)}</b><br>${esc(c.text.slice(0,260))}${c.text.length>260?'…':''}`; draw(); if (innerWidth<861) $('#pj-r').scrollIntoView({behavior:'smooth'}); }
const decide = (id,i,b) => run(()=>post(`/api/projects/${id}/candidates/${i}`, b));
const REASONS = ['Começo fraco','Falta contexto','Final ruim','Assunto fraco','Longo demais','Curto demais','Repetido','Fora do canal','Outro'];
function reject(id,i,cur){ if (cur==='rejected') return decide(id,i,{decision:''}); dialog('Por que rejeitar?', `<p class="hint" style="margin:0 0 12px">O motivo ensina o agente a escolher melhor neste canal.</p><div class="chips">${REASONS.map(r=>`<button onclick="closeDialog();decide('${id}',${i},{decision:'rejected',reason:'${r}'})">${r}</button>`).join('')}</div>`, `<button onclick="closeDialog()">Cancelar</button>`); }
function adjust(id,i){
  const c=cand(id,i); dialog('Ajustar corte', `<label class="l" for="cj-t" style="margin-top:0">Título</label><input id="cj-t" value="${esc(c.title)}"><div class="grid2">${[['a','Começa em',c.start],['b','Termina em',c.end]].map(([k,l,v])=>`<div><label class="l" for="cj-${k}">${l}</label><input id="cj-${k}" value="${fmt(v)}"><div class="nudge">${[-5,-1,1,5].map(d=>`<button onclick="cj('${k}',${d})">${d>0?'+':'−'}${Math.abs(d)}s</button>`).join('')}</div></div>`).join('')}</div>
    <div class="row mt"><button class="small" onclick="play('${id}',${i},parseT($('#cj-a').value),parseT($('#cj-a').value)+4)">Ouvir o começo</button><button class="small" onclick="play('${id}',${i},parseT($('#cj-b').value)-4,parseT($('#cj-b').value))">Ouvir o final</button></div><p class="hint">Sugestão da IA: ${fmt(c.ai_start)} a ${fmt(c.ai_end)}.</p>`,
    `<button onclick="closeDialog()">Cancelar</button><button class="primary" onclick="saveCj('${id}',${i})">Salvar e aprovar</button>`);
}
function cj(k,d){ const e=$('#cj-'+k); e.value=fmt(Math.max(0,parseT(e.value)+d)); }
async function saveCj(id,i){ if (await decide(id,i,{decision:'approved',title:$('#cj-t').value,start:parseT($('#cj-a').value),end:parseT($('#cj-b').value)})) closeDialog(); }
async function again(id){ if (confirm('Procurar cortes de novo? As sugestões atuais são trocadas; os clipes prontos ficam.')) act(id,'retry'); }
async function delProj(id,ch){ if (!confirm('Apagar este projeto e todos os clipes dele?')) return; await run(()=>post(`/api/projects/${id}/delete`),'Projeto apagado'); location.hash=`#/canal/${ch}/projetos`; }

const QL = {ok:'g',aviso:'y',falha:'r'};
function qcList(c){ const i=c.inspection; return i ? `<h4 class="mt">Inspeção</h4><div class="qc">${i.items.map(x=>`<div><span class="dot ${QL[x.level]}"></span><span>${esc(x.name)}</span><span class="muted">${esc(x.detail)}</span></div>`).join('')}</div>${i.corrected?`<p class="hint">${esc(i.corrected)}</p>`:''}` : ''; }
function qcBadge(c){ const i=c.inspection; if (!i||c.status!=='done') return ''; const f=i.items.filter(x=>x.level==='falha').length, a=i.items.filter(x=>x.level==='aviso').length; return `<div class="r"><span class="tag ${f?'r':a?'y':'g'}">${f?plural(f,'falha','falhas')+' na inspeção':a?`Inspeção: ${plural(a,'aviso','avisos')}`:'Inspeção: tudo certo'}</span></div>`; }
function credits(c){ const l=(c.beats||[]).filter(b=>b.credit); return l.length?`<details class="r"><summary style="cursor:pointer">${plural(l.length,'insert','inserts')}: origem e licença</summary><ul class="pl">${l.map(b=>`<li>${esc(b.text)}: ${b.credit.page?`<a href="${esc(b.credit.page)}" target="_blank" rel="noopener">${esc(b.credit.source)}</a>`:esc(b.credit.source)}${b.credit.author?', '+esc(b.credit.author):''}. ${b.credit.free?`<span class="ok">${esc(b.credit.license)}</span>`:`<span class="warnc">Licença ${esc(b.credit.license||'não informada')}: confira antes de publicar</span>`}</li>`).join('')}</ul></details>`:''; }

function tHist(){
  const T = {canal:'Canal',identidade:'Identidade',referencia:'Referência',blueprint:'Blueprint',skill:'Skill',projeto:'Projeto',analise:'Análise',decisao:'Decisão',correcao:'Correção'};
  const say = h => { const d=h.dados; switch(h.tipo){ case 'decisao': return `${({approved:'Aprovou',rejected:'Rejeitou'})[d.decisao]||'Mudou'} "${d.titulo}"${d.motivo?` (${d.motivo})`:''}${Math.abs(d.inicio-d.ia_inicio)>.5||Math.abs(d.fim-d.ia_fim)>.5?`, de ${Math.round(d.ia_fim-d.ia_inicio)} s para ${Math.round(d.fim-d.inicio)} s`:''}`; case 'correcao': return `Ajustou o clipe "${d.titulo}", de ${Math.round(d.ia_fim-d.ia_inicio)} s para ${Math.round(d.fim-d.inicio)} s${Object.keys(d.efeitos||{}).length?', com mudança nos efeitos':''}`; case 'skill': return `${d.skill} v${d.versao}: ${d.acao}${d.motivo?`. ${d.motivo}`:''}`; case 'blueprint': return `Versão ${d.versao}, com ${d.referencias} referências`; case 'analise': return `${d.recomendados} cortes recomendados`; default: return [d.acao,d.titulo,d.nome].filter(Boolean).join(': '); } };
  return `<section class="panel"><div class="ph1"><h2>Histórico</h2></div><div class="pb">${CH.history.map(h=>`<div class="act"><span class="tag">${T[h.tipo]||h.tipo}</span><div class="grow">${esc(say(h))}</div><span class="hint" style="margin:0">${ago(h.t)}</span></div>`).join('')||'<div class="hint">Nada ainda.</div>'}</div></section>`;
}

// ---------- Modelos de IA ----------
function vModels(){
  if (!MODELS||!CFG) return;
  const on = m => CFG.llm_provider===m, use = (m, dis) => on(m) ? '<span class="tag g">Em uso</span>' : `<button class="small primary" ${dis?'disabled':''} onclick="setCfg({llm_provider:'${m}'});draw();toast('Agora a IA é: '+aiLabel())">Usar</button>`;
  const cl = ACC?.claude, g = ACC?.go, sel = (id, opts, cur, k) => `<select id="${id}" onchange="setCfg({${k}:this.value})">${cur&&!opts.includes(cur)?`<option selected>${esc(cur)}</option>`:''}${cur?'':'<option value="">Escolha um modelo</option>'}${opts.map(o=>`<option ${o===cur?'selected':''}>${esc(o)}</option>`).join('')}</select>`;
  setPage(`<div class="title"><div><h1>Modelos de IA</h1><p class="hint">As Skills funcionam com qualquer um deles. Se o escolhido falhar ou bater o limite, a IA do computador assume, quando estiver instalada.</p></div></div>
  ${localTop()}
  <h2>Outras opções</h2>
  <div class="provs">
    <section class="prov ${on('claude')?'on':''}"><h3>Claude ${use('claude',!cl?.logged)}</h3><p>Usa a sua assinatura pelo Claude Code oficial. O login é feito nele; o ClipForge não vê a sua senha nem guarda o acesso. Enxerga imagens.</p>
      ${!cl?'<p class="hint">Verificando</p>':!cl.installed?`<p>Instale o Claude Code e volte aqui:</p><code class="c">npm install -g @anthropic-ai/claude-code</code>`:cl.logged?`<p class="ok">Conta conectada</p><label class="l" style="margin:0" for="m-cl">Modelo</label>${sel('m-cl',cl.models,CFG.claude_model,'claude_model')}`:''}
      <div class="end">${cl?.installed&&!cl.logged?`<button class="primary" onclick="claudeLogin(this)">Entrar com a conta Claude</button>`:''}<button class="small" onclick="accounts()">Verificar de novo</button></div></section>
    <section class="prov ${on('opencode-go')?'on':''}"><h3>OpenCode Go ${use('opencode-go',!g?.logged||!CFG.go_model)}</h3><p>Usa a sua assinatura Go. Você confirma um código no site do OpenCode; a senha não passa pelo app.</p>
      ${g?.login?.code?`<p>Confirme este código na página que abriu:</p><div class="code">${esc(g.login.code)}</div><a href="${esc(g.login.url)}" target="_blank" rel="noopener">Abrir a página de novo</a>`:''}${g?.login?.error||g?.error?`<p class="bad">${esc(g.login?.error||g.error)}</p>`:''}
      ${g?.logged?`<p class="ok">Conta conectada</p><label class="l" style="margin:0" for="m-go">Modelo</label>${sel('m-go',g.models,CFG.go_model,'go_model')}`:''}
      <div class="end">${g?.account?`<button class="small" onclick="run(async()=>{await post('/api/accounts/go/logout');await accounts()},'Você saiu da conta')">Sair da conta</button>`:g?`<button class="primary" onclick="goLogin()">Entrar com o OpenCode</button>`:''}</div>
      <details class="adv"><summary style="padding:0;font-size:13.5px">Usar uma chave do Console</summary><input type="password" class="mt" placeholder="oc_sk_…" value="${esc(CFG.go_key)}" onchange="CFG.go_key=this.value.trim();post('/api/config',CFG).then(accounts)"></details></section>
    <section class="prov ${on('ollama')?'on':''}"><h3>Ollama ${use('ollama',!CFG.ollama_model)}</h3><p>Usa os modelos do Ollama aberto neste computador.</p><label class="l" style="margin:0" for="m-ob">Endereço</label><input id="m-ob" value="${esc(CFG.ollama_base)}" onchange="setCfg({ollama_base:this.value.trim()})">
      ${vModels.ollama?`<label class="l" style="margin:0">Modelo</label>${sel('m-ol',vModels.ollama,CFG.ollama_model,'ollama_model')}`:CFG.ollama_model?`<p>Modelo: <b>${esc(CFG.ollama_model)}</b></p>`:''}<div class="end"><button class="small" onclick="findOllama()">Procurar modelos</button></div></section>
    <section class="prov ${on('api')?'on':''}"><h3>Groq ou outra API ${use('api',!CFG.llm_api_key&&!/localhost|127\.0\.0\.1/.test(CFG.llm_api_base))}</h3><p>Qualquer serviço compatível com OpenAI: Groq, Gemini, OpenRouter, LM Studio e outros.</p>
      ${[['llm_api_base','Endereço'],['llm_api_model','Modelo'],['llm_api_key','Chave']].map(([k,l])=>`<div><label class="l" style="margin:0 0 4px" for="m-${k}">${l}</label><input id="m-${k}" ${k==='llm_api_key'?'type="password"':''} value="${esc(CFG[k])}" onchange="setCfg({${k}:this.value.trim()})"></div>`).join('')}</section>
    <section class="prov ${on('opencode')?'on':''}"><h3>Grátis na nuvem ${use('opencode')}</h3><p>Sem conta e sem chave, pelo Pollinations. Responde uma vez a cada 45 segundos e não enxerga imagens, então o estudo visual usa a IA do computador.</p></section>
    <section class="prov ${on('none')?'on':''}"><h3>Sem IA ${use('none')}</h3><p>Os cortes são escolhidos só pelo ritmo da fala. Não estuda canais.</p></section>
  </div>
  ${localAi()}
    <details class="adv"><summary>Mais opções da IA no computador</summary>
    <label class="l" for="m-wh">IA que transcreve o áudio</label><select id="m-wh" onchange="useWhisper(this.value)">${MODELS.whisper.map(m=>`<option value="${esc(m.file)}" ${m.file===CFG.whisper_model?'selected':''}>${esc(m.name)}, ${m.installed?'no computador':'baixa '+gb(m.size_mb)}</option>`).join('')}</select>
    <label class="l" for="m-vi">IA que vê os quadros das referências</label><select id="m-vi" onchange="setCfg({vision_provider:this.value})">${[['','A mesma dos cortes'],['local','No computador (Gemma 4 com visão)'],['claude','Claude'],['opencode-go','OpenCode Go'],['ollama','Ollama'],['api','Outra API']].map(([v,l])=>`<option value="${v}" ${v===CFG.vision_provider?'selected':''}>${l}</option>`).join('')}</select>
    <p class="hint">No computador, ela precisa do Gemma 4 E4B e do arquivo de visão, em <a href="#/ferramentas">Ferramentas</a>.</p>
    <div class="row mt"><button onclick="testAi(this)">Testar a IA em uso</button><span class="hint" id="ai-test" style="margin:0"></span></div></details></section>`, 'modelos');
}
/* IA no computador: um botão que resolve tudo e, abaixo, a lista com um veredito por modelo. */
const FIT = {bem:['g','Roda bem'], devagar:['y','Roda devagar'], nao:['r','Não roda neste PC']};
function localTop(){
  const M = MACHINE?.machine; if (!M) return '';
  const t = tierInfo(MACHINE.recommended), have = installed('llm',t.llm_file)&&installed('whisper',t.whisper_file), using = CFG.llm_provider==='local'&&CFG.llm_local_model===t.llm_file;
  const dl = activeDownloads(), tot = dl.reduce((a,d)=>a+(d.total||0),0), got = dl.reduce((a,d)=>a+d.downloaded,0), m = llmInfo(t.llm_file);
  const pc = [M.ram_gb?`${n1(M.ram_gb)} GB de memória`:'', M.cpu?`${M.cpu} (${M.cores} núcleos)`:`${M.cores} núcleos`, M.gpu?`placa ${M.gpu}`:'', M.disk_gb!=null?`${n1(M.disk_gb)} GB livres`:''].filter(Boolean).join(' · ');
  return `<section class="card" style="border-color:var(--red)"><h2>IA grátis neste computador</h2><p class="hint">${esc(pc)}</p>
    <p class="mt" style="font-size:16px">O ideal para este PC é o conjunto <b>${esc(t.name)}</b>: ${esc(t.desc)} Usa o ${esc(m?.name.replace(/ \(Q4_K_M\)/,''))}, funciona sem internet e não tem limite de uso.</p>
    ${dl.length?`<div class="mt"><b>Baixando: ${tot?Math.round(got/tot*100):0}%</b> <span class="muted">${gb(got/1e6)} de ${gb(tot/1e6)}</span><div class="bar" style="margin-top:8px"><div style="width:${tot?got/tot*100:0}%"></div></div><p class="hint">Pode usar o app enquanto isso.</p></div>`
     : using&&have?`<p class="mt ok"><b>Pronta e em uso.</b></p>`:`<div class="row mt wrap"><button class="primary big" onclick="setupLocal('${t.id}')">${have?'Usar a IA deste computador':'Preparar a IA ideal para este PC'}</button>${have?'':`<span class="hint" style="margin:0">Baixa cerca de ${gb(t.size_mb)}, uma vez só. Não precisa configurar nada.</span>`}</div>`}</section>`;
}
function localAi(){
  const F = MACHINE?.fits||{}, ord = {bem:0,devagar:1,nao:2}, rec = tierInfo(MACHINE?.recommended)?.llm_file;
  const l = [...MODELS.llm].sort((a,b)=>(b.file===rec)-(a.file===rec) || (ord[F[a.file]?.level]??1)-(ord[F[b.file]?.level]??1));
  return `<section class="card"><h2>Escolher outro modelo aberto</h2><p class="hint">Todos são gratuitos e baixados do Hugging Face. O app conferiu cada um com este computador.</p><div class="mt">${l.map(m=>{
    const cur = CFG.llm_provider==='local'&&m.file===CFG.llm_local_model, p = dlPct('llm',m.file), f = F[m.file], v = f&&FIT[f.level], no = f?.level==='nao'&&!m.installed;
    return `<div class="aim ${cur?'on':''}"><div class="grow"><b>${esc(m.name.replace(/ \(Q4_K_M\)/,''))}</b> ${v?`<span class="tag ${v[0]}">${v[1]}</span>`:''} ${m.file===rec?'<span class="tag inv">Ideal para este PC</span>':''}<div class="hint" style="margin:3px 0 0">${esc(f?.why||m.desc||'')} ${m.installed?'<span class="ok">Já está no computador.</span>':p!==null?`Baixando ${p}%.`:`Baixa ${gb(m.size_mb)}.`}</div></div>
      ${cur?'<span class="tag g">Em uso</span>':`<button class="small" ${no||p!==null?'disabled':''} onclick="useModel('${esc(m.file)}').then(draw)">${m.installed?'Usar':'Baixar e usar'}</button>`}</div>`; }).join('')}</div>`;
}
async function accounts(){ ACC = await api('/api/accounts'); draw(); }
async function claudeLogin(b){ b.disabled=true; b.textContent='Conclua o login no navegador'; await run(()=>post('/api/accounts/claude/login'),'Conta Claude conectada'); await accounts(); }
async function goLogin(){ const r = await run(()=>post('/api/accounts/go/login')); if (!r) return; await accounts(); const t = setInterval(async()=>{ if (parts()[0]!=='modelos') return clearInterval(t); await accounts(); if (ACC.go.logged || !ACC.go.login?.code){ clearInterval(t); if (ACC.go.logged) toast('Conta do OpenCode conectada. Escolha um modelo.'); } }, 4000); }
async function findOllama(){ const r = await run(()=>api('/api/accounts/ollama')); if (r){ vModels.ollama=r.models; draw(); if (!r.models.length) toast('O Ollama não tem modelos. Baixe um com "ollama pull".'); } }
async function testAi(b){ b.disabled=true; $('#ai-test').textContent='Testando'; try { const r=await post('/api/test-llm',CFG); $('#ai-test').textContent='Respondeu: '+r.reply.slice(0,90); } catch(e){ $('#ai-test').textContent=e.message; } b.disabled=false; }

// ---------- Ferramentas ----------
const TS = {installed:['g','Instalado'],missing:['','Não instalado'],update:['y','Atualização disponível'],downloading:['live','Baixando'],error:['r','Erro'],broken:['r','Arquivo incompleto']};
function vTools(){
  if (!TOOLS) return setPage('<div class="title"><h1>Ferramentas</h1></div><div class="panel empty">Verificando</div>','ferr');
  const row = (t, btn) => `<div class="srow"><span class="dot ${TS[t.status][0]}"></span><div class="grow"><b>${esc(t.name)}</b><span class="d">${esc(t.what)}${t.version?` · ${esc(t.version)}`:''}${t.size_mb?` · ${gb(t.size_mb)}`:''}${t.error?` · <span class="bad">${esc(t.error)}</span>`:''}</span></div><span class="tag">${TS[t.status][1]}${t.progress!=null?' '+Math.round(t.progress*100)+'%':''}${t.latest?' '+esc(t.latest):''}</span>${btn}</div>`;
  const free = TOOLS.free_bytes;
  setPage(`<div class="title"><div><h1>Ferramentas</h1><p class="hint">O que já está instalado e íntegro não é baixado de novo.</p></div></div>
    <section class="panel"><div class="ph1"><h2>Programas</h2></div>${TOOLS.tools.map(t=>row(t, t.id==='ytdlp'?`<button class="small" onclick="ytdlp(this)">${t.status==='missing'?'Instalar':'Atualizar'}</button>`:t.status==='missing'?'<span class="hint" style="margin:0">Reinstale o ClipForge: este programa vem no pacote.</span>':'')).join('')}</section>
    <section class="panel"><div class="ph1"><h2>Modelos</h2><span class="tag">${free!=null?`${n1(free/1e9)} GB livres`:''}</span></div>${TOOLS.models.map(m=>row(m, m.status==='installed'?`<button class="small ghost danger" onclick="delM('${m.kind}','${esc(m.file)}')">Remover</button>`:m.status==='downloading'?'':`<button class="small" ${free!=null&&free<m.size_mb*1.05e6?'disabled title="Falta espaço no disco"':''} onclick="getM('${m.kind}','${m.id}')">Baixar</button>`)).join('')}</section>
    <section class="card"><h3>Pasta dos modelos</h3><p class="hint">Trocar a pasta não move nem apaga os modelos que já existem.</p><div class="row mt"><input id="md" aria-label="Pasta dos modelos" value="${esc(TOOLS.models_dir)}"><button onclick="setDir()">Usar esta pasta</button></div>
      <label class="l">Modelo de outro lugar (link direto do arquivo)</label><div class="row wrap"><select id="cu-k" style="width:180px"><option value="llm">IA (.gguf)</option><option value="whisper">Transcrição (.bin)</option></select><input id="cu-u" class="grow" placeholder="https://huggingface.co/…"><button onclick="run(async()=>{await post('/api/models/download',{kind:$('#cu-k').value,url:$('#cu-u').value});TOOLS=await api('/api/tools');$('#cu-u').value=''},'Baixando')">Baixar</button></div>
      <p class="hint">Dados do app: ${esc(TOOLS.data_dir)}</p></section>`,'ferr');
}
async function getM(kind,id){ await run(async()=>{ await post('/api/models/download',{kind,id}); TOOLS=await api('/api/tools'); },'Baixando'); draw(); }
async function delM(kind,file){ if (!confirm(`Remover ${file} do computador?`)) return; await run(async()=>{ await post('/api/models/delete',{kind,file}); await refreshModels(); TOOLS=await api('/api/tools'); },'Removido'); draw(); }
async function ytdlp(b){ b.disabled=true; const r=await run(()=>post('/api/tools/ytdlp')); if (r) toast(r.output); TOOLS=await api('/api/tools'); draw(); }
async function setDir(){ const d=$('#md').value; document.activeElement?.blur(); await run(async()=>{ await post('/api/tools/models-dir',{dir:d}); CFG=await api('/api/config'); await refreshModels(); TOOLS=await api('/api/tools'); },'Pasta alterada'); draw(); }

// ---------- Chaves das fontes de inserts ----------
const KEYS = [['brave_key','Brave Search'],['pexels_key','Pexels'],['google_key','Google: chave da API'],['google_cx','Google: ID do mecanismo de pesquisa'],['reddit_id','Reddit: ID do aplicativo'],['reddit_secret','Reddit: segredo do aplicativo'],['x_bearer','X: Bearer Token']];
function renderKeys(){ const e=$('#keys'); if (e.contains(document.activeElement)) return; e.innerHTML = KEYS.map(([k,l])=>`<div><label class="l" for="k-${k}">${l}</label><input id="k-${k}" type="password" autocomplete="off" placeholder="Não configurada" value="${esc(CFG[k])}" onchange="setCfg({${k}:this.value.trim()})"></div>`).join(''); }

// ---------- Assistente ----------
const chatCh = () => parts()[0]==='canal' ? parts()[1] : '';
const SUG = {'':['O que você consegue fazer?','Crie um canal de cortes de podcast','Quais projetos estão em andamento?'], c:['O que falta para este canal produzir?','Explique o molde deste canal','O que você aprendeu com as minhas correções?','Escreva um roteiro para um clipe do canal']};
async function loadChat(reset){ if (!$('#chat')) return; const ch=chatCh(); if (reset) CHAT=null; try { CHAT = {...await api('/api/agent?channel='+encodeURIComponent(ch)), ch}; } catch(e){ return; } drawChat(); if (CHAT.busy) setTimeout(()=>{ if (CHAT?.ch===chatCh()) loadChat(); }, 1300); }
function drawChat(){
  const el=$('#chat'); if (!el||!CFG) return;
  if (!el.querySelector('.msgs')) el.innerHTML=`<div class="ph1"><h2>Assistente</h2><button class="small ghost" onclick="run(async()=>{await post('/api/agent',{channel:chatCh(),clear:true});await loadChat()})">Limpar</button></div><div id="c-plan"></div><div class="msgs" id="c-m" aria-live="polite"></div><form class="say" onsubmit="sendChat(event)"><input id="c-i" aria-label="Mensagem" placeholder="Digite o que você precisa" autocomplete="off"><button class="primary" id="c-b">Enviar</button></form>`;
  const c=CHAT?.chat, m=$('#c-m'); if (!c) return;
  $('#c-plan').innerHTML = c.plan.length?`<div class="plan">${c.plan.map(p=>`<div class="${p.done?'d':''}">${esc(p.text)}</div>`).join('')}</div>`:'';
  const N={list_channels:'Consultou os canais',channel:'Consultou o canal',reference:'Consultou uma referência',blueprint:'Leu o Blueprint',skills:'Consultou as Skills',projects:'Consultou os projetos',candidates:'Consultou os cortes',transcript:'Leu a transcrição',clip:'Consultou um clipe',history:'Leu o histórico',list_files:'Listou arquivos',read_file:'Leu um arquivo',plan:'Atualizou o plano',create_channel:'Criou um canal',update_identity:'Mudou a identidade',add_reference:'Adicionou uma referência',make_molde:'Pediu o molde',activate_skill:'Aprovou uma Skill',propose_update:'Propôs uma mudança',new_project:'Criou um projeto',decide:'Decidiu um corte',produce:'Pediu a produção',edit_clip:'Mudou um clipe',remember:'Guardou na memória',write_note:'Gravou uma nota'};
  let h = c.messages.map(x=>x.role==='tool'?`<details class="bub tool"><summary>${esc(N[x.tool]||x.tool)}${x.ok?'':' <span class="bad">(não deu certo)</span>'}</summary><pre>${esc(x.text.slice(0,3000))}</pre></details>`:`<div class="bub ${x.role}">${esc(x.text)}</div>`).join('');
  if (!c.messages.length) h=`<div class="bub">Olá! Posso estudar canais, encontrar cortes e produzir clipes. Você pode pedir:</div><div class="sug">${SUG[chatCh()?'c':''].map(s=>`<button class="small" onclick="say(this.textContent)">${s}</button>`).join('')}</div>`;
  if (c.pending) h+=`<div class="bub ask"><b>Posso fazer isto?</b>\n${esc(c.pending.what)}<div class="acts"><button class="small primary" onclick="allow(true)">Autorizar</button><button class="small" onclick="allow(false)">Não</button></div></div>`;
  if (c.error) h+=`<div class="err">${esc(c.error)}</div>`;
  if (CHAT.busy) h+=`<div class="bub think">Trabalhando</div>`;
  if (m._h!==h){ m._h=h; m.innerHTML=h; m.scrollTop=m.scrollHeight; }
  const b=$('#c-b'); b.textContent=CHAT.busy?'Parar':'Enviar'; b.classList.toggle('primary',!CHAT.busy);
}
async function sendChat(e){ e.preventDefault(); if (CHAT?.busy) return run(()=>post('/api/agent',{channel:chatCh(),stop:true})); const i=$('#c-i'), t=i.value.trim(); if (!t) return; i.value=''; await say(t); }
async function say(text){ try { await post('/api/agent',{channel:chatCh(),text}); setTimeout(loadChat,150); } catch(e){ toast(e.message); } }
async function allow(a){ try { await post('/api/agent',{channel:chatCh(),allow:a}); setTimeout(loadChat,150); } catch(e){ toast(e.message); } }

(async()=>{ await refresh(); $('#ver').textContent='v'+((await api('/api/version').catch(()=>({}))).version||''); await poll(); await go(); if (!configured() && !location.hash) location.hash='#/rapido'; })();
