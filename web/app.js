const demo=document.body.dataset.preview==='yes';
// The isolated demonstration shares the view code, never the bound project's API or routes.
const studioSandbox=location.pathname==='/demo';
const apiRoot=studioSandbox?'/api/demo/':'/api/';
const studioNav=['studio','任务中心','rocket'];
const pages=studioSandbox?[studioNav]:[studioNav,['overview','项目总览','grid'],['room','会话记录','send'],['flow','节点工作流','flow'],['images','图片工坊','box'],['control','运行控制','control'],['memory','记忆管理','memory'],['logs','运行日志','logs'],['cost','成本统计','cost'],['forum','Moltbook 论坛','compass'],['tests','模型测试','run'],['settings','系统设置','settings']];
const label={waiting:'等待定时发送',Lead:'API（curl）',Api:'API（curl）',Agy:'agy CLI',Codex:'Codex CLI',Claude:'Claude CLI',ready:'就绪',paused:'已暂停',pausing:'暂停中',stopped:'已停止',queued:'待执行',running:'执行中',done:'已完成',failed:'失败',cancelled:'已终止',interrupted:'已中断',superseded:'已重试',iteration:'项目迭代',research:'信息更新',core:'核心记忆',exploration:'探索记忆'};
const memNames={core:'核心记忆',iteration:'迭代记忆',exploration:'探索记忆'};
const actLabels={resume:'启动 / 恢复',pause:'暂停派单',stop:'停止运行',research:'手动信息更新',iteration:'手动项目迭代',end_cycle:'结束当前周期',auto_on:'开启自动循环',auto_off:'关闭自动循环',retry:'重试'};
const $=id=>document.getElementById(id);
const esc=s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const mention=n=>n.includes(' ')?'@{'+n+'}':'@'+n;
const fmt=n=>Number(n||0).toLocaleString('zh-CN');
const clock=t=>t?new Date(t*1000).toLocaleTimeString('zh-CN',{hour12:false}):'—';
const dateTime=t=>t?new Date(t*1000).toLocaleString('zh-CN',{hour12:false}):'—';
const current=s=>s.cycles.findLast(c=>!c.ended);
const getMember=id=>db.state.team.find(m=>m.id===id);
const stageOf=m=>'顺序 '+(m.stage??1);
const memberInfo=m=>stageOf(m)+' · '+(m.position||'项目成员');
const orderedTeam=team=>[...team].sort((a,b)=>(a.stage??1)-(b.stage??1));
const validPage=key=>pages.some(p=>p[0]===key);
let db=demo?readDemo():null,page=validPage(location.hash.slice(1))?location.hash.slice(1):'studio';
let tab='core',query='',logq='',span=7,draft='',edit=false,toastTimer,refreshing=false,jobOpen=null,lastRender='';
function notify(s){$('toast').textContent=s;$('toast').classList.add('show');clearTimeout(toastTimer);toastTimer=setTimeout(()=>$('toast').classList.remove('show'),3500)}
let projectToken='',projectChanged=false;
function projectHeaders(){
    const headers={'X-Evo-Request':'1'};
    if(projectToken)headers['X-Evo-Project']=projectToken;
    return headers;
}
function showProjectChange(){
    if(projectChanged)return;
    projectChanged=true;
    const dialog=document.createElement('dialog');
    dialog.id='project-changed';
    dialog.innerHTML='<h2>项目已切换</h2><p class="copy">此页面已停止提交数据，未保存的内容仍保留在页面中。</p><a class="primary" href="/">进入当前项目</a> <button class="outline">查看原页面</button>';
    dialog.querySelector('button').onclick=()=>dialog.close();
    document.body.append(dialog);
    $('badge').textContent='项目已切换';
    dialog.showModal();
}
async function request(route,p){
    if(demo)return demoRequest(route,p);
    if(projectChanged)throw Error('项目已切换，请刷新后操作');
    const opt={headers:projectHeaders()};if(p){opt.method='POST';opt.headers['Content-Type']='application/json';opt.body=JSON.stringify(p);}
    const res=await fetch(apiRoot+route,opt);if(res.status===204)return null;let v;try{v=await res.json()}catch{throw Error('本机服务未响应，请检查启动窗口')}
    if(v.project_changed)showProjectChange();
    if(res.ok&&!studioSandbox&&route.split('?')[0]==='state')projectToken=res.headers.get('X-Evo-Project');
    if(!res.ok)throw Error(v.error||'请求失败');return v;
}
let refreshId=0;
async function refresh(force=false){
    if(projectChanged||(refreshing && !force))return;
    refreshing=true;
    const id=++refreshId;
    try{
        if(!demo){
            const updated=await request('state'+(!force&&db?'?revision='+db.state.revision:''));
            // A button may force a newer read while the previous poll is still in flight.
            if(id!==refreshId)return;
            if(updated){db=updated;applyPolicy(db.settings?.policy);}
        }
        // The server advances revision for every saved change. Avoid serializing
        // the complete job log on each 204 response.
        const key=(demo?JSON.stringify(db):String(db.state.revision))+quietNow();
        if(force||key!==lastRender){lastRender=key;render();}
        $('badge').textContent=studioSandbox?'离线模拟':demo?'交互演示':'本机已连接';
        if(['room','settings'].includes(page))await refreshRoom();
        if(jobOpen!==null && $('dialog').open)await updateJobLog(jobOpen);
    }catch(e){if(!projectChanged&&id===refreshId){$('badge').textContent='连接中断';if(!db)$('main').textContent=e.message;}}
    finally{if(id===refreshId)refreshing=false;}
}
function nav(){
    if(studioSandbox){
        document.body.classList.add('studio-sandbox');
        $('page-name').textContent='任务中心';
        $('nav').innerHTML='<a href="/" class="outline">'+ico('grid')+'返回项目</a>';
        $('side-mode').textContent='独立演示环境';
        $('side-detail').textContent='无须配置密钥';
        return;
    }
    $('nav').innerHTML=pages.map(([key,title,icon])=>'<button data-page="'+key+'" title="'+title+'" '+(page===key?'aria-current="page"':'')+'>'+ico(icon)+'<span>'+title+'</span></button>').join('');
    $('page-name').textContent=pages.find(p=>p[0]===page)[1];
    $('side-mode').textContent=demo?'本地演示环境':'Windows 本机';
    $('side-detail').textContent=demo?'演示记录保存在此浏览器':'本机调度器';
    $('badge').textContent=demo?'交互演示':'本机已连接';
    if(!demo){
        $('project-label').textContent=db.project;
        $('project-label').title=db.root;
        $('switch-project').hidden=false;
    }
}
function pageHead(title,sub){return '<div class="pagehead"><h1>'+title+'</h1><p>'+sub+'</p></div>'}
function head(icon,title,extra=''){return '<div class="panelhead"><h2 class="sectiontitle">'+ico(icon)+title+'</h2>'+extra+'</div>'}
function go(key,text){return '<button class="flat" data-page="'+key+'">'+text+'</button>'}
function btn(action,style='outline',title=actLabels[action]){return '<button class="'+style+'" data-action="'+action+'">'+esc(title)+'</button>'}
function modeText(){const s=db.state;return s.mode==='ready'&&(s.auto||current(s)||s.jobs.some(j=>j.status==='running'))?'运行中':label[s.mode]||s.mode}
function indicator(){const s=db.state;return '<span class="state '+(s.mode==='ready'?'':'wait')+'"><i class="light"></i>'+esc(modeText())+'</span>'}
function totals(jobs){let input=0,output=0,dollars=0,known=0,reported=0,finished=0;for(const j of jobs){const u=j.usage||{};input+=u.input||0;output+=u.output||0;if(u.input!=null||u.output!=null)reported++;if(typeof u.usd==='number'){known++;dollars+=u.usd}if(j.ended)finished++;}return{input,output,dollars,known,reported,finished};}
function metrics(){
    const s=db.state,t=totals(s.jobs),running=s.jobs.filter(j=>j.status==='running').length;
    const items=[['box','已报告 Token',t.reported?fmt(t.input+t.output):'—'],['usd','已报告费用',t.known?'$'+t.dollars.toFixed(3):'—'],['team','执行中成员',running+' / '+s.team.length],['cycle','完成迭代',s.cycles.filter(c=>c.phase==='iteration'&&c.status==='done').length+' 轮']];
    return '<div class="metricgrid">'+items.map(([ic,txt,value])=>'<div class="metric"><span class="metric-icon">'+ico(ic)+'</span><div><small>'+txt+'</small><strong>'+value+'</strong></div></div>').join('')+'</div>';
}
function chart(){
    const jobs=db.state.jobs,today=new Date();today.setHours(0,0,0,0);const days=[];
    for(let i=span-1;i>=0;i--){const dt=new Date(today);dt.setDate(dt.getDate()-i);const next=new Date(dt);next.setDate(dt.getDate()+1);const group=jobs.filter(j=>j.ended*1000>=dt.getTime()&&j.ended*1000<next.getTime());days.push({title:(dt.getMonth()+1)+'/'+dt.getDate(),...totals(group)});}
    const w=390,h=126,x=i=>37+i*(w-49)/(span-1),max=Math.max(100,...days.map(d=>Math.max(d.input,d.output))),y=v=>96-v/max*77;
    const tick=(n)=>n>=1000?(n/1000).toFixed(n%1000?1:0)+'k':String(Math.round(n));
    const grid=[0,.5,1].map(p=>'<path d="M37 '+y(p*max)+' H380" stroke="#69779f" opacity=".24"/><text x="31" y="'+(y(p*max)+4)+'" text-anchor="end">'+tick(p*max)+'</text>').join('');
    function line(key,color){const pts=days.map((d,i)=>[x(i),y(d[key])]);const path=pts.map(([a,b],i)=>(i?'L':'M')+a.toFixed(2)+' '+b.toFixed(2)).join(' ');return (key==='input'?'<path d="'+path+' L'+x(span-1)+' 96 L37 96 Z" fill="url(#under)"/>':'')+'<path d="'+path+'" fill="none" stroke="'+color+'" stroke-width="2.5" stroke-linejoin="round"/>'+pts.filter((_,i)=>span<=7||i%4===0).map(([a,b])=>'<circle cx="'+a+'" cy="'+b+'" r="2.8" fill="'+color+'"/>').join('');}
    const labels=days.map((d,i)=>i===0||i===span-1||(span===7?i%2===0:i%7===0)?'<text x="'+x(i)+'" y="118" text-anchor="middle">'+d.title+'</text>':'').join('');
    const plot=days.some(d=>d.reported)?'<svg role="img" aria-label="最近 '+span+' 天的输入和输出 Token 折线图" viewBox="0 0 '+w+' '+h+'"><defs><linearGradient id="under" x2="0" y1="0" y2="1"><stop stop-color="#538ffb" stop-opacity=".25"/><stop offset="1" stop-color="#538ffb" stop-opacity=".01"/></linearGradient></defs>'+grid+line('input','#64b7ff')+line('output','#bf91ff')+labels+'</svg>':'<p class="empty">收到模型用量后，这里会显示每日趋势。</p>';
    return '<section class="panel chart">'+head('cost','Token 消耗趋势','<select id="chart-span" aria-label="趋势时间范围"><option value="7" '+(span===7?'selected':'')+'>7 天</option><option value="30" '+(span===30?'selected':'')+'>30 天</option></select>')+'<div class="legend"><span><i style="background:#64b7ff"></i>输入</span><span><i style="background:#bf91ff"></i>输出</span></div><div class="plot">'+plot+'</div></section>';
}
function cyclePanel(){
    const s=db.state,c=current(s),research=c?.phase==='research';const stages=research?['延续探索主题','检索信息来源','整理研究线索','保存探索记忆']:['读取项目记忆','统筹制定计划','成员执行任务','复核与归档'];
    const active=c?({plan:research?1:1,work:2,review:3}[c.step]??0):-1;
    return '<section class="panel run">'+head('run','运行状态','<span class="pill">'+(c?label[c.phase]:'待启动')+'</span>')+'<div class="runbody"><div class="ring" style="--pct:'+((active+1)*25||2)+'%"><div class="ringcore">'+ico(research?'compass':'rocket')+'<b>'+(s.mode!=='ready'?label[s.mode]:c?(research?'探索中':'迭代中'):'已就绪')+'</b><small>'+(c?'周期 #'+c.id:'等待任务')+'</small></div></div><ol class="timeline">'+stages.map((v,i)=>'<li class="'+(i<active?'done':i===active?'active':'')+'"><span>'+v+'</span><em>'+(i<active?'完成':i===active?(s.mode==='ready'?'当前':'已挂起'):'待处理')+'</em></li>').join('')+'</ol></div><div class="runfoot"><p>双周期调度 · '+(s.auto?'自动循环':'手动控制')+'</p>'+go('control','管理运行')+'</div></section>';
}
function teamPanel(){
    const s=db.state;
    return '<section class="panel team">'+head('team','Agent 团队',go('settings','管理成员'))+'<div class="agentgrid">'+orderedTeam(s.team).map(m=>{const j=s.jobs.find(x=>x.member_id===m.id&&x.status==='running');return '<button class="agent" data-agent="'+esc(m.id)+'"><span class="avatar"></span><b>'+esc(m.name)+'</b><small title="'+esc(memberInfo(m))+'">'+esc(memberInfo(m))+'</small><small class="'+(j?'busy':'')+'">'+(j?'执行中':label[m.engine])+'</small></button>'}).join('')+'</div></section>';
}
function composer(){
    const s=db.state;return '<section class="panel composer">'+head('send','消息调度','<span class="hint">按成员名称投递</span>')+'<form id="compose-form"><div class="composebar"><label class="sr" for="message">发送给成员的消息</label><input type="text" id="message" value="'+esc(draft)+'" placeholder="'+esc(mention(s.team[0].name)+' 请规划下一轮迭代')+'" maxlength="9000" autocomplete="off" required><button class="primary" type="submit">发送任务</button></div><div class="sendmeta"><div class="mentions">'+orderedTeam(s.team).map(m=>'<button type="button" class="mention" title="'+esc(memberInfo(m))+'" data-mention="'+esc(m.id)+'">'+esc(mention(m.name))+'</button>').join('')+'</div>'+manualPermission()+'</div></form></section>';
}
function tabs(){return '<div class="tabs">'+Object.entries(memNames).map(([key,v])=>'<button class="tab '+(tab===key?'on':'')+'" aria-pressed="'+(tab===key)+'" data-tab="'+key+'">'+v+'</button>').join('')+'</div>'}
function memCard(){const entry=db.state.memories.findLast(m=>m.kind===tab);return '<section class="panel">'+head('memory','项目记忆',go('memory','全部'))+tabs()+'<div class="excerpt"><b>'+(entry?esc(entry.source):'暂无记录')+'</b><p>'+esc(entry?entry.text.slice(0,55):'本类记忆将在保存后显示。')+'</p></div></section>'}
function logsMini(){return '<section class="panel">'+head('logs','最近日志',go('logs','全部'))+'<div class="logmini">'+db.state.events.slice(-4).reverse().map(([t,text])=>'<div class="logrow"><time>'+clock(t)+'</time><span>'+esc(text)+'</span></div>').join('')+(db.state.events.length?'':'<p class="empty">等待第一条运行记录</p>')+'</div></section>'}
function controlsCard(){const s=db.state;return '<section class="panel">'+head('control','控制中心')+'<div class="controlstack">'+(s.mode==='ready'?btn('pause','primary','暂停派单'):btn('resume','primary','恢复派单'))+btn('stop','stop','停止运行')+go('settings','系统设置')+'<button class="flat" data-export>导出记录</button></div></section>'}
function overview(){return '<section class="projecthead"><div class="landscape" role="img" aria-label="项目封面"></div><div><h1>'+esc(db.project)+'</h1><p>'+esc(demo?'校园订单与配送协作服务':db.root)+'</p></div>'+indicator()+'</section><div class="overview">'+cyclePanel()+'<div class="stats">'+metrics()+chart()+'</div>'+teamPanel()+composer()+'<div class="lower">'+memCard()+logsMini()+controlsCard()+'</div></div>'}
function jobStatus(j){return db.waiting?.includes(j.id)?'waiting':j.status}
function jobList(jobs){return jobs.length?'<div class="joblist">'+jobs.slice().reverse().map(j=>'<button class="listitem" data-job="'+j.id+'"><span><b>'+esc(mention(j.addressed_as))+' · '+esc(j.prompt.slice(0,68))+'</b><small>#'+j.id+' · '+esc(label[j.actor])+' · '+dateTime(j.created)+'</small>'+(j.status==='failed'&&j.error?'<small class="error">'+esc(j.error.slice(0,160))+'</small>':'')+'</span><span class="statusword '+esc(j.status)+'">'+esc(label[jobStatus(j)]||j.status)+'</span></button>').join('')+'</div>':'<p class="empty">暂无任务。通过 @成员名称 投递第一条消息。</p>'}
function displayKey(kind){return 'evoagent.display.'+(db.root||db.project)+'.'+kind}
function hiddenRecords(kind){
    try{return JSON.parse(localStorage.getItem(displayKey(kind))||'null');}catch{return null;}
}
function shownJobs(){
    const hidden=new Set(hiddenRecords('jobs')||[]);
    return db.state.jobs.filter(j=>!hidden.has(j.id)||!j.ended||db.waiting?.includes(j.id));
}
function displayOptions(kind){
    const count=kind==='jobs'?db.state.jobs.length-shownJobs().length:hiddenRecords(kind)||0;
    return '<div class="actions"><button type="button" class="flat" data-tidy="'+kind+'">'+(kind==='jobs'?'隐藏已结束':'清空显示')+'</button>'+
      (count?'<button type="button" class="flat" data-undo-tidy="'+kind+'">恢复 '+count+' 条</button>':'')+'</div>';
}
function tidy(kind,undo){
    const key=displayKey(kind);
    if(undo)localStorage.removeItem(key);
    else {
        const value=kind==='jobs'?db.state.jobs.filter(j=>j.ended&&!db.waiting?.includes(j.id)).map(j=>j.id):db.state.events.length;
        localStorage.setItem(key,JSON.stringify(value));
    }
    render();notify(undo?'已恢复显示':'仅在本浏览器隐藏，原始记录保留');
}
function controlPage(){const s=db.state,c=current(s);return pageHead('运行控制','向成员投递消息，查看队列和周期进度。')+'<div class="pagegrid">'+composer()+'<section class="panel">'+head('control','调度器',indicator())+'<div class="actions">'+btn('resume','primary','启动 / 恢复')+btn('pause')+btn('stop','stop')+'</div><p class="copy">暂停会等待当前任务收尾。停止会请求终止执行中的任务，保留待执行队列。</p></section><section class="panel">'+head('cycle','双周期调度','<span class="pill">'+(s.auto?'自动循环':'手动模式')+'</span>')+'<div class="actions">'+btn(s.auto?'auto_off':'auto_on','outline')+(c?btn('end_cycle','outline'):btn('iteration')+btn('research'))+'</div><p class="copy">'+(c?'当前 · '+label[c.phase]+' #'+c.id:'下一阶段 · '+label[s.next_phase])+'</p>'+scheduleRow()+'</section><section class="panel wide">'+head('logs','任务队列',displayOptions('jobs'))+jobList(shownJobs())+'</section></div>'}
function records(){
    const rows=db.state.memories.filter(m=>m.kind===tab&&[m.text,m.source,''+m.id].join(' ').toLowerCase().includes(query.toLowerCase())).reverse();
    return rows.length?rows.map(m=>'<article class="entry"><div class="metarow">#'+m.id+' · '+dateTime(m.time)+' · '+esc(m.source)+(m.cycle?' · 周期 #'+m.cycle:'')+'</div><h3>'+esc(m.verification)+'</h3><p>'+esc(m.text)+'</p></article>').join(''):'<div class="empty">没有匹配的记忆记录。</div>';
}
function memoryPage(){return pageHead('记忆管理','核心记忆按版本保留，迭代记录与探索线索按周期追加。')+'<section class="panel">'+head('memory','项目记忆','<button class="outline" data-new-memory>保存核心记忆版本</button>')+'<div class="tools">'+tabs()+'<input id="memory-query" class="search" aria-label="搜索记忆" placeholder="搜索内容或来源" value="'+esc(query)+'"></div><div id="records">'+records()+'</div></section>'}
function logRecords(){const rows=db.state.events.slice(hiddenRecords('logs')||0).filter(([t,s])=>(dateTime(t)+s).toLowerCase().includes(logq.toLowerCase())).reverse();return rows.length?rows.map(([t,s])=>'<div class="entry logrow"><time>'+dateTime(t)+'</time><span>'+esc(s)+'</span></div>').join(''):'<p class="empty">暂无匹配日志。</p>'}
function logsPage(){return pageHead('运行日志','按时间查找操作与调度记录。任务详情包含 CLI 输出。')+'<section class="panel">'+head('logs','事件记录','<div class="actions">'+displayOptions('logs')+'<button class="outline" data-export>导出记录</button></div>')+'<div class="tools"><input class="search" id="log-query" aria-label="筛选日志" placeholder="搜索事件或日期" value="'+esc(logq)+'"></div><div id="log-records">'+logRecords()+'</div></section>'}
function settingRow(k,v){return '<div class="setting"><strong>'+esc(k)+'</strong><small>'+esc(v)+'</small></div>'}
function costPage(){const s=db.state;return pageHead('成本统计','仅汇总接口实际报告的用量。缺失的费用显示为待报告。')+'<div class="pagegrid"><div class="wide">'+metrics()+'</div>'+chart()+'<section class="panel">'+head('team','成员用量')+s.team.map(m=>{const t=totals(s.jobs.filter(j=>j.member_id===m.id));return settingRow(m.name,(t.reported?fmt(t.input+t.output)+' Token':'用量待报告')+' · '+(t.known?'$'+t.dollars.toFixed(4):'费用待报告'))}).join('')+'<p class="copy">缓存与推理分项在各任务详情中显示。</p></section></div>'}
function render(){
    if(!db)return;const active=document.activeElement;const focusId=active?.id;const sel=(active?.tagName==='INPUT')?[active.selectionStart,active.selectionEnd]:null;
    nav();
    if(page==='studio'){renderStudio();return;}
    if(page==='images'){if(!$('image-studio'))$('main').innerHTML=imageStudio();return;}
    if(page==='flow'){renderFlow();return;}
    if(page==='room'){
        if(!$('room-pane')){$('main').innerHTML=roomPage();roomViewKey='';}
        paintRoom();return;
    }
    $('main').innerHTML=({overview,control:controlPage,memory:memoryPage,logs:logsPage,cost:costPage,settings:settingsPage,tests:modelTests,forum:forumPage})[page]();
    if(page==='settings')updateSystem();
    if(focusId&&$(focusId)&&!$('dialog').open){const el=$(focusId);el.focus({preventScroll:true});if(sel&&el.type==='text')el.setSelectionRange(sel[0],sel[1]);}
}
function navigate(key){if(!validPage(key))return;page=key;history.replaceState(null,'','#'+key);render();if(['room','settings'].includes(key))refreshRoom();window.scrollTo(0,0)}
function modal(title,html){$('dlgtitle').textContent=title;$('dlgbody').innerHTML=html;if(!$('dialog').open)$('dialog').showModal();}
function dismiss(){$('dialog').close();jobOpen=null;}
function formError(e){const x=$('dialog').open&&$('dlg-error');if(x)x.textContent=e.message;else notify(e.message)}
function participant(id){
    const m=getMember(id);if(!m)return;
    const jobs=db.state.jobs.filter(j=>j.member_id===id);
    modal(m.name,'<div class="meta">'+esc(memberInfo(m))+' · '+esc(label[m.engine])+'</div><div class="modal-actions"><button class="primary" data-direct="'+esc(m.id)+'">发消息</button><button class="outline" data-rename="'+esc(m.id)+'">编辑成员</button></div><div class="detail"><h3>最近任务</h3>'+jobList(jobs.slice(-5))+'</div>');
}
function openJob(id){
    const j=db.state.jobs.find(x=>x.id===Number(id));if(!j)return;jobOpen=j.id;const m=getMember(j.member_id),u=j.usage||{};
    modal('任务 #'+j.id,'<p class="meta">投递给 '+esc(mention(j.addressed_as))+(m&&m.name!==j.addressed_as?' · 当前名 '+esc(m?.name):'')+' · '+esc(memberInfo(j))+' · '+esc(label[j.actor])+'</p><div id="job-live"></div><div class="detail"><h3>任务</h3><pre>'+esc(j.prompt)+'</pre><h3>最近输出事件</h3><pre id="job-log">正在读取…</pre></div>');updateJobLog(j.id);
}
function liveInfo(j){
    const u=j.usage||{},run=db.state.studio?.find(r=>r.id===j.parent);
    let actions='';
    if(run)actions='<div class="modal-actions"><button class="outline" data-st-run="'+run.id+'">查看任务中心计划 #'+run.id+'</button></div>';
    else if(['failed','cancelled','interrupted'].includes(j.status))actions='<div class="modal-actions"><button class="outline" data-retry="'+j.id+'">按当前调用配置重试</button></div>';
    return '<div class="detail">'+settingRow('状态',label[jobStatus(j)])+settingRow('文件权限',run?.demo?'仅演示目录':j.api_read?'仅本次读取项目文本':j.edit?'编辑独立工作树':'未授权写入')+settingRow('请求模型',j.profile?.model||'本机默认')+settingRow('接口返回模型',j.usage?.model||'未报告')+(j.actor==='Api'&&j.extra_calls?settingRow('API 请求数',1+j.extra_calls):'')+(j.delivery?settingRow('会话',historyLabel({...j.delivery,stage:j.stage,edit:j.edit,lookup:j.lookup})):'')+(j.parent?settingRow('上级任务','#'+j.parent):'')+(j.cycle?settingRow('所属周期','#'+j.cycle):'')+settingRow('开始 / 结束',clock(j.started)+' / '+clock(j.ended))+(j.pid?settingRow('宿主进程 PID',j.pid):'')+(j.exit_code!=null?settingRow('退出码',j.exit_code):'')+(j.workspace?settingRow('隔离工作树',j.workspace):'')+settingRow('输入 / 输出 Token',(u.input??'—')+' / '+(u.output??'—'))+settingRow('缓存输入 / 推理 Token',(u.cached??'—')+' / '+(u.reasoning??'—'))+settingRow('已报告费用',u.usd!=null?'$'+u.usd:'待报告')+refsFor(j)+(j.output?'<h3>结果</h3><pre>'+esc(j.output)+'</pre>':'')+(j.changes?'<h3>修改范围</h3><pre>'+esc(j.changes)+'</pre>':'')+(j.error?'<h3>失败原因</h3><pre>'+esc(j.error)+'</pre>':'')+actions+'</div>';
}
async function updateJobLog(id){const j=db.state.jobs.find(j=>j.id===id);if(!j||!$('job-live'))return;$('job-live').innerHTML=liveInfo(j);try{
    const lines=demo?(j.output?[j.output]:[]):(await request('log/'+id)).events.slice(-22).map(v=>clock(v.time)+' '+v.stream+' · '+v.text);
    if(jobOpen===id&&$('job-log'))$('job-log').textContent=lines.join('\n')||'暂无执行事件';
}catch(e){if(jobOpen===id&&$('job-log'))$('job-log').textContent=e.message}}
async function action(name,id){await request('control',{action:name,id});await refresh(true);notify(actLabels[name]+' · 已记录')}
function fillMention(id){const m=getMember(id);if(!m)return;if(!['overview','control'].includes(page))navigate('control');
    draft=mention(m.name)+' '+draft.replace(/^@(?:\{[^}]*\}|[^\s{}]+)\s*/u,'');const input=$('message');input.value=draft;input.focus();input.setSelectionRange(draft.length,draft.length);}
function exportData(){const blob=new Blob([JSON.stringify(db,null,2)],{type:'application/json'});const url=URL.createObjectURL(blob),a=document.createElement('a');a.href=url;a.download=demo?'EvoAgent-demo.json':'EvoAgent-records.json';a.click();setTimeout(()=>URL.revokeObjectURL(url),2000);}
document.addEventListener('click',async ev=>{
    const b=ev.target.closest('button');if(!b)return;
    try{
        if(b.hasAttribute('data-forum-status')){await loadForumAccount(true);return}
        if(b.hasAttribute('data-join-forum')){joinForumDialog();return}
        if(b.dataset.tidy||b.dataset.undoTidy){tidy(b.dataset.tidy||b.dataset.undoTidy,!!b.dataset.undoTidy);return}
        if(b.hasAttribute('data-gemini-preset') || b.hasAttribute('data-luna-preset')){
            const endpoint='https://dsh.xiemaike.cc.cd/cpa/v1';
            if($('call-endpoint').value!==endpoint)$('call-key').value='';
            $('call-model').value=b.hasAttribute('data-luna-preset')?'gpt-6-luna':'gemini-4-neon-xhigh';$('call-endpoint').value=endpoint;$('call-protocol').value='chat';showEndpoint();return
        }
        if(b.hasAttribute('data-room-example')){roomQuick();return}
        if(b.hasAttribute('data-room-switch')){await roomFilter(!hiddenView);return}
        if(b.dataset.roomHide){await roomCommand(hiddenView?'restore':'hide',{id:Number(b.dataset.roomHide)});notify(hiddenView?'已恢复显示':'仅隐藏显示，可在已隐藏中恢复');return}
        if(b.hasAttribute('data-room-clear')){
            if(!roomData?.lastId)return;
            if(!confirm(hiddenView?'恢复所有隐藏记录？':'只清空会话显示，历史上下文、任务和用量都会保留。可在“已隐藏”恢复。'))return;
            await roomCommand(hiddenView?'restore':'hide',{through:roomData.lastId});if(hiddenView)await roomFilter(false);return;
        }
        if(b.dataset.roomNext){
            const j=db.state.jobs.find(x=>x.id===Number(b.dataset.roomNext));if(!j)return;
            roomTarget=j.member_id;loadAnswers();answerPrefs.delete(roomTarget);roomMode='discussion';roomDelay=0;roomPasses=1;roomSource='auto';$('room-target').value=roomTarget;$('room-delay').value=0;
            syncRoomOptions();$('room-message').focus();notify('已选中 '+mention(j.addressed_as)+'，输入追问即可继续');return
        }
        if(b.dataset.roomCancel){
            if(confirm('取消本批所有待发总结及未完成任务？已完成的文件改动会保留。'))await roomCommand('cancel',{round:b.dataset.roomCancel});
            return;
        }
        if(b.hasAttribute('data-room-settings')){roomSettings();return}
        if(b.hasAttribute('data-room-report')){b.disabled=true;try{await roomCommand('report',{});notify('进度快照已发布');}finally{b.disabled=false}return}
        if(b.hasAttribute('data-room-older')){roomLimit+=60;await refreshRoom();return}
        if(b.hasAttribute('data-config')){configDialog();return}
        if(b.hasAttribute('data-import-command')){importCommand();return}
        if(b.dataset.probe){b.disabled=true;try{await startProbe(b.dataset.probe)}finally{b.disabled=false}return}
        if(b.hasAttribute('data-hours')){hoursDialog();return}
        if(b.hasAttribute('data-hours-off')){await request('schedule',{hours:null});dismiss();await refresh(true);return}
        if(b.id==='close'){dismiss();return}
        if(b.dataset.page){navigate(b.dataset.page);return}
        if(b.dataset.tab){tab=b.dataset.tab;render();return}
        if(b.dataset.mention){fillMention(b.dataset.mention);return}
        if(b.dataset.agent){participant(b.dataset.agent);return}
        if(b.dataset.direct){dismiss();fillMention(b.dataset.direct);return}
        if(b.dataset.rename||b.hasAttribute('data-add')){jobOpen=null;editMember(b.dataset.rename);return}
        if(b.dataset.job){openJob(b.dataset.job);return}
        if(b.dataset.retry){await action('retry',Number(b.dataset.retry));return}
        if(b.hasAttribute('data-new-memory')){modal('保存核心记忆版本','<form id="memory-form"><label for="core-note">核心记忆全文</label><textarea id="core-note" maxlength="12000" required>'+esc(db.state.memories.findLast(m=>m.kind==='core')?.text||'')+'</textarea><p class="meta">本次保存将追加一个可追溯版本。</p><div class="modal-actions"><button class="primary">保存版本</button></div><div class="error" id="dlg-error"></div></form>');return}
        if(b.hasAttribute('data-export')){exportData();return}
        if(b.dataset.confirm){const act=b.dataset.confirm;dismiss();await action(act);return}
        if(b.dataset.action){const act=b.dataset.action;
            if(['stop','end_cycle','auto_on'].includes(act)){const desc={stop:'终止执行中的任务，保留队列、输出和检查点。',end_cycle:'关闭当前周期并暂停调度，已生成的工作树和记录将保留。',auto_on:demo?'开始演示双周期切换，预览按 12 秒推进一轮。':'启动持续调度；统筹请求和执行成员可能产生实际用量。'}[act];
                modal(actLabels[act],'<p class="modalcopy">'+desc+'</p><div class="modal-actions"><button class="primary" data-confirm="'+act+'">确认'+actLabels[act]+'</button></div>');}
            else await action(act);
        }
    }catch(e){notify(e.message)}
});
document.addEventListener('input',e=>{switch(e.target.id){case'room-delay':roomDelay=Number(e.target.value);break;case'room-message':roomDraft=e.target.value;break;case'forum-term':forumDraft=e.target.value;break;case'message':draft=e.target.value;break;case'memory-query':query=e.target.value;$('records').innerHTML=records();break;case'log-query':logq=e.target.value;$('log-records').innerHTML=logRecords();break;}});
document.addEventListener('change',async e=>{
    if(e.target.closest('#room-compose')){changeRoomOptions(e.target);return;}
    if(e.target.id==='member-engine'){methodFields();return;}
    if(e.target.id==='call-protocol'){normalizeAddress(false);return;}
    if(e.target.id==='call-endpoint'){normalizeAddress(true);return;}
    if(e.target.id==='forum-research'){
        e.target.disabled=true;
        try{await request('moltbook/research',{enabled:e.target.checked});await refresh(true);}
        catch(err){notify(err.message);render();}
        return;
    }
    if(e.target.id==='chart-span'){span=Number(e.target.value);render();}if(e.target.id==='edit-mode')edit=e.target.checked;});
let sending=false;
document.addEventListener('submit',async e=>{
    e.preventDefault();if(sending)return;sending=true;
    try{
        if(e.target.id==='room-compose'){
            if(!roomData?.policy||roomError)throw Error('请等待会话设置加载完成');
            const input=$('room-message'),original=input.value,text=original.trim();if(!text)throw Error('请输入消息');
            const button=e.target.querySelector('button[type=submit]');button.disabled=true;
            try{
                await roomCommand('message',{text,target:roomTarget,mode:roomMode,schedule:roomSchedule,edit:$('room-edit').checked,readFiles:$('room-read').checked,
                    source:policy.network===false?'off':roomSource,delayMinutes:Number($('room-delay').value),...answerBody()});
                if(hiddenView)await roomFilter(false);
                roomRead=false;roomDelay=0;roomPasses=1;if(roomSource!=='off')roomSource='auto';if($('room-delay'))$('room-delay').value=0;
                if(roomDraft===original){roomDraft='';if($('room-message'))$('room-message').value='';}
                roomEdit=defaultEdit();if($('room-mode'))syncRoomOptions();notify('消息已发布');
            }finally{button.disabled=false}return;
        }
        if(e.target.id==='room-schedule'){
            await roomCommand('settings',{enabled:$('room-enabled').checked,minutes:Number($('room-minutes').value),policy:policyFromForm()});
            dismiss();notify('会话与汇报设置已保存');return;
        }
        if(e.target.id==='forum-search'){await loadForumPosts($('forum-term').value);return;}
        if(e.target.id==='forum-registration'){
            const submit=e.target.querySelector('button[type=submit],button.primary');submit.disabled=true;
            try{
                forumAccount=await request('moltbook/register',{name:$('forum-name').value,description:$('forum-description').value});
                dismiss();notify('已注册，请打开认领链接');render();
            }catch(err){await loadForumAccount(false);throw err;}finally{submit.disabled=false;}
            return;
        }
        if(e.target.id==='hours-form'){
            await request('schedule',{hours:{start:$('quiet-start').value,end:$('quiet-end').value}});
            dismiss();notify('非迭代时段已保存');
        }
        if(e.target.id==='compose-form'){const message=$('message').value;const v=await request('messages',{message,edit:edit&&canEdit()});if(draft===message)draft='';edit=defaultEdit();notify('任务 #'+v.id+' 已入队');}
        if(e.target.id==='member-form'){
            const test=e.submitter?.value==='test';
            const saved=await saveMember(e.target);dismiss();if(e.target.dataset.toCanvas){await refresh(true);renderFlow.memberAdded(saved.id,e.target.dataset.toCanvas);}
            if(test){await startProbe(saved.id);if(saved.folder_warning)notify(saved.folder_warning);return}notify(saved.folder_warning||'成员已保存');
        }
        if(e.target.id==='project-config'){await saveConfig();}
        if(e.target.id==='memory-form'){await request('memory',{text:$('core-note').value});dismiss();tab='core';notify('核心记忆版本已保存');}
        await refresh(true);
    }catch(err){formError(err)}finally{sending=false;if(page==='room')paintRoom()}
});
$('close').innerHTML=ico('close');$('dialog').addEventListener('close',()=>{jobOpen=null});document.querySelector('[data-icon="grid"]').innerHTML=ico('grid');
window.addEventListener('hashchange',()=>{const p=location.hash.slice(1);if(validPage(p)&&page!==p)navigate(p)});
refresh(true);setInterval(()=>{if(demo)demoTick();refresh();},1200);

document.addEventListener('input',e=>{if(e.target.id==='call-endpoint')showEndpoint();});
