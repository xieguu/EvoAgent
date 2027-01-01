const methods=['Codex','Claude','Agy','Api'];
function inputField(id,title,value='',attrs=''){
    return '<label>'+esc(title)+'<input id="'+id+'" value="'+esc(value??'')+'" '+attrs+'></label>';
}
function settingsPage(){
    const c=db.settings;
    const displayPath=value=>value.replace(/^\\\\\?\\UNC\\/i,'\\\\').replace(/^\\\\\?\\(?=[a-z]:\\)/i,'');
    const members=orderedTeam(db.state.team).map(m=>'<div class="setting member-setting"><div><strong>'+esc(mention(m.name))+
        '</strong><div class="meta">'+esc(memberInfo(m))+' · '+esc(label[m.engine])+' · '+esc(effectiveMethod(m.engine,m.profile).model||'CLI 默认模型')+
        '</div></div><div class="actions"><button class="outline" data-rename="'+esc(m.id)+'">编辑成员</button>'+
        '<button class="outline" data-probe="'+esc(m.id)+'">测试响应</button></div></div>').join('');
    return pageHead('系统设置','配置团队、会话权限和本机自动化。')+
        '<div class="pagegrid">'+systemPanel()+themePanel()+policyPanel()+'<section class="panel wide">'+head('team','团队成员','<button class="outline" data-add>添加成员</button>')+members+
        '<p class="copy">执行顺序按数字从小到大排列，按序并行时同号成员一起运行。成员配置和任务记录按 @成员名 分别保存在助手文件目录中。</p></section>'+
        '<section class="panel local-config">'+head('settings','本机配置','<button class="outline" data-config>编辑配置</button>')+
        settingRow('程序版本',db.version)+settingRow('目标项目目录',displayPath(db.root))+
        (db.session_dir?settingRow('助手文件目录',displayPath(db.session_dir)):'')+
        (db.config_file?settingRow('项目配置文件',displayPath(db.config_file)):'')+
        (db.database_file?settingRow('项目数据库',displayPath(db.database_file)):'')+
        settingRow('并发上限',c.daily_reported_usd_limit?'1（费用逐项结算）':c.max_parallel_tasks)+
        settingRow('单项超时',c.timeout+' 秒')+'</section><section class="panel">'+head('cycle','自动运行配置','<button class="outline" data-config>编辑配置</button>')+
        '<div class="setting"><strong>'+(db.state.auto?'自动循环已开启':'自动循环已关闭')+'</strong>'+btn(db.state.auto?'auto_off':'auto_on')+'</div>'+
        settingRow('周期内编辑',c.cycle_edits?'允许编辑独立工作树':'只读')+scheduleRow()+settingRow('迭代目标',c.iteration_goal||'待设置')+settingRow('探索关键词',c.research_query||'待设置')+
        settingRow('每周期 / 每日派单上限',(c.cycle_cap??'未设置')+' / '+(c.day_cap??'未设置'))+'</section></div>';
}
const protocols={chat:['Chat Completions','/chat/completions'],responses:['Responses','/responses'],anthropic:['Anthropic Messages','/messages']};
function apiAddress(raw){
    const url=new URL(raw.trim());
    if(!['http:','https:'].includes(url.protocol)||url.username||url.password||url.search||url.hash)throw Error('请输入不含密钥和查询串的基础 URL');
    let path=url.pathname.replace(/\/+$/,'');
    for(const [name,[,suffix]] of Object.entries(protocols)){
        if(path.endsWith(suffix))return {base:url.origin+path.slice(0,-suffix.length),protocol:name};
    }
    return {base:url.origin+(path||'/v1'),protocol:null};
}
function effectiveMethod(method,raw={}){
    const d=(method==='Api'?db.defaults.api:method==='Codex'?db.defaults.codex:{});
    const p={...raw};
    for(const k of ['entry','model','provider','effort','endpoint'])if(!p[k])p[k]=d[k]||'';
    if(method==='Api'){
        let inferred;try{const a=apiAddress(p.endpoint);inferred=a.protocol;p.endpoint=a.base;}catch{}
        let local=false;try{local=p.endpoint===apiAddress(d.endpoint).base;}catch{}
        p.protocol=raw.protocol||inferred||(local?d.protocol:'chat')||'chat';
    }
    return p;
}
function showEndpoint(){
    const node=$('wire-preview');if(!node)return;
    try{const a=apiAddress($('call-endpoint').value);node.textContent='请求地址　'+a.base+protocols[$('call-protocol').value][1];}
    catch{node.textContent='请填写完整的 http(s) 基础 URL';}
}
function normalizeAddress(infer){
    try{const a=apiAddress($('call-endpoint').value);if(infer&&a.protocol)$('call-protocol').value=a.protocol;$('call-endpoint').value=a.base;}catch{}
    showEndpoint();
}
let methodDrafts={},activeMethod=null;
function editMember(id){
    const m=getMember(id),initial=m?.engine||'Codex',p=effectiveMethod(initial,m?.profile||{});
    methodDrafts={};methodDrafts[initial]=p;activeMethod=null;
    const method='<label>调用方式<select id="member-engine">'+methods.map(k=>'<option value="'+k+'" '+(k===m?.engine?'selected':'')+'>'+esc(label[k])+'</option>').join('')+'</select></label>';
    const stage=inputField('member-stage','执行顺序（1–999，同号并行）',m?.stage??1,'type="number" min="1" max="999" required');
    modal(m?'编辑成员':'添加成员','<form class="inputs" id="member-form" data-id="'+esc(id||'')+'">'+
        inputField('member-name','成员名称',m?.name,'required maxlength="64"')+inputField('member-position','职位 / 职责（选填）',m?.position||'','maxlength="80" placeholder="不影响执行顺序和讨论"')+stage+method+
        '<div data-for="Codex Claude Agy">'+inputField('call-entry','调用入口',p.entry,'placeholder="自动识别，或填写程序的完整路径"')+'</div>'+
        inputField('call-model','模型名称',p.model,'placeholder="CLI 留空使用本机默认模型"')+
        '<div class="model-fields" data-for="Codex">'+inputField('call-provider','模型提供方',p.provider,'placeholder="例如 agentrouter"')+
        inputField('call-effort','推理强度',p.effort,'placeholder="例如 high、xhigh、max，由模型决定"')+
        '<details><summary>从 Codex 启动命令提取参数</summary><label>现有命令<textarea id="import-command" rows="2" placeholder="codex.cmd -c model_provider=&quot;agentrouter&quot; -m your-model-id -c model_reasoning_effort=&quot;max&quot;"></textarea></label>'+
        '<button type="button" class="outline" data-import-command>提取入口和模型参数</button><p class="copy" id="import-note">任务权限由只读或独立工作树模式决定。</p></details></div>'+
        '<div class="model-fields" data-for="Api">'+'<label>请求协议<select id="call-protocol">'+Object.entries(protocols).map(([k,[t]])=>'<option value="'+k+'">'+t+'</option>').join('')+'</select></label>'+
        '<button type="button" class="outline" data-luna-preset>填入 GPT-6 Luna 网关</button> <button class="outline" type="button" data-gemini-preset>填入 Gemini 4 Neon xhigh 网关</button><p class="copy">仅填入地址、模型与协议。密钥请单独输入或沿用同一服务已保存的凭据。</p>'+
        inputField('call-endpoint','API 基础 URL',p.endpoint,'placeholder="https://服务地址/v1"')+'<p id="wire-preview" class="copy"></p>'+
        inputField('call-key','API 密钥','','type="password" autocomplete="new-password" placeholder="'+(p.credential?'已保存，同一服务可沿用':'留空时使用匹配的本机凭据')+'"')+
        (p.credential?'<label class="check"><input type="checkbox" id="clear-key">清除已保存的密钥</label>':'')+'</div>'+
        '<p class="copy" data-for="Agy">使用 agy 的流式 JSON 接口。只读任务在临时目录运行，接收项目文件清单和 Git 状态。</p>'+
        '<p class="copy" data-for="Codex Api">'+esc(db.defaults.status)+' · '+esc(db.defaults.source)+'</p>'+
        '<div class="error" id="dlg-error" role="alert"></div><div class="modal-actions"><button class="outline" type="submit" value="test">保存并测试</button><button class="primary" type="submit" value="save">保存成员</button></div></form>');
    methodFields();$('member-name').focus();
}
function methodFields(){
    const method=$('member-engine').value;
    const fields={model:'call-model',entry:'call-entry',provider:'call-provider',effort:'call-effort',endpoint:'call-endpoint',protocol:'call-protocol'};
    if(method!==activeMethod){
        if(activeMethod){const prev=methodDrafts[activeMethod]||{};for(const [k,id] of Object.entries(fields))prev[k]=$(id).value;methodDrafts[activeMethod]=prev;}
        const p=methodDrafts[method]||effectiveMethod(method);
        for(const [k,id] of Object.entries(fields))$(id).value=p[k]||(k==='protocol'?'chat':'');
        activeMethod=method;showEndpoint();
    }
    $('member-form').querySelectorAll('[data-for]').forEach(el=>el.hidden=!el.dataset.for.split(' ').includes(method));
    $('call-model').required=method==='Api';
    $('call-endpoint').required=method==='Api';
}
function importCommand(){
    const raw=$('import-command').value.trim();
    const parts=raw.match(/(?:[^\s"']+|"[^"]*"|'[^']*')+/g)?.map(t=>t.replace(/["']/g,''))||[];
    if(!parts.length||!/(?:^|[\\/])codex(?:\.cmd|\.exe|\.js)?$/i.test(parts[0]))throw Error('请输入以 codex、codex.cmd 或 Codex 完整路径开头的命令');
    const extracted={'call-entry':parts[0]}, skipped=[];
    for(let n=1;n<parts.length;n++){
        const flag=parts[n];
        if((flag==='-m'||flag==='--model')&&parts[n+1])extracted['call-model']=parts[++n];
        else if((flag==='-c'||flag==='--config')&&parts[n+1]){
            const pair=parts[++n].match(/^(model_provider|model_reasoning_effort)=(.+)$/);
            if(pair)extracted[pair[1]==='model_provider'?'call-provider':'call-effort']=pair[2];else skipped.push(flag);
        }else skipped.push(flag);
    }
    for(const [id,val] of Object.entries(extracted))$(id).value=val;
    $('import-note').textContent=skipped.length?'已提取调用参数。以下参数未导入：'+skipped.join(' '):'已提取，可保存并测试。';
}
async function saveMember(form){
    const method=$('member-engine').value,isApi=method==='Api',isCodex=method==='Codex';
    const val=id=>$(id).value.trim();
    const original=getMember(form.dataset.id);
    const saved=original?.engine===method?original.profile:{};
    const inherited=effectiveMethod(method,saved);
    const keep=(key,value)=>!saved?.[key]&&value===inherited[key]?'':value;
    const address=isApi?apiAddress(val('call-endpoint')).base:'';
    const protocol=isApi?val('call-protocol'):null;
    return request('member',{id:form.dataset.id||null,name:val('member-name'),position:val('member-position')||'项目成员',
        stage:Number(val('member-stage')),engine:method,
        profile:{entry:isApi?'':keep('entry',val('call-entry')),model:keep('model',val('call-model')),
            provider:isCodex?keep('provider',val('call-provider')):'',effort:isCodex?keep('effort',val('call-effort')):'',
            endpoint:isApi?keep('endpoint',address):'',protocol:isApi?((!saved?.protocol&&!saved?.endpoint&&address===inherited.endpoint&&protocol===inherited.protocol)?null:protocol):null},
        api_key:isApi?val('call-key'):'',clear_key:!!$('clear-key')?.checked});
}

function modelTests(){
    const tests=db.state.jobs.filter(j=>j.role==='probe');
    const cards=orderedTeam(db.state.team).map(m=>{
        const j=tests.findLast(t=>t.member_id===m.id);
        const pending=j&&['running','queued'].includes(j.status);
        return '<section class="panel">'+head('team',esc(mention(m.name)),'<button class="outline" data-probe="'+esc(m.id)+'" '+(pending?'disabled':'')+'>测试响应</button>')+
            settingRow('当前配置',label[m.engine]+' · '+(m.profile.model||'默认模型'))+
            (j?settingRow('最近测试',label[j.status]+' · #'+j.id+' · '+label[j.actor]+' · '+(j.profile.model||'默认模型'))+
            (j.ended&&j.started?settingRow('用时',(j.ended-j.started)+' 秒'):'')+
            (j.output||j.error?'<pre class="probe-result">'+esc(j.error||j.output)+'</pre>':'')+
            '<button class="flat" data-job="'+j.id+'">查看测试记录</button>':'<p class="copy">尚未测试</p>')+
            '<button class="flat" data-rename="'+esc(m.id)+'">编辑成员</button></section>';
    }).join('');
    return pageHead('模型测试','发送一次简短的真实请求，检查当前配置能否收到模型回复。测试计入用量。')+
        (db.state.mode!=='ready'?'<div class="panel"><p>调度器已暂停或停止，测试将等待恢复。</p>'+btn('resume','outline','启动 / 恢复')+'</div>':'')+
        '<div class="pagegrid">'+cards+'</div>';
}
async function startProbe(id){
    const j=await request('model-test',{id});await refresh(true);navigate('tests');notify('测试 #'+j.id+' 已入队');
}

const configFields=[
    ['project_name','项目名称','text'],['max_parallel_tasks','最大并发任务数','number'],['task_timeout_secs','单项任务超时（秒）','number'],
    ['codex_path','默认 Codex 入口','text'],['claude_path','默认 Claude 入口','text'],
    ['iteration_goal','迭代目标','text'],['iteration_interval_secs','迭代后等待（秒）','number'],['research_interval_secs','探索后等待（秒）','number'],
    ['research_query','探索关键词','text'],['max_calls_per_cycle','每周期派单上限','number'],['max_calls_per_day','每日派单上限','number'],
    ['daily_reported_usd_limit','每日已报告费用上限（美元）','number']
];
function configDialog(){
    const c=db.settings;
    const vals={...c,project_name:db.project,task_timeout_secs:c.timeout,max_calls_per_cycle:c.cycle_cap,max_calls_per_day:c.day_cap};
    modal('编辑项目配置','<form class="inputs" id="project-config">'+configFields.map(([key,title,type])=>
        inputField('cfg-'+key,title,vals[key],'type="'+type+'" '+(type==='number'?'min="0" step="'+(key==='daily_reported_usd_limit'?'any':'1')+'"':'')+
            (['project_name','max_parallel_tasks','task_timeout_secs'].includes(key)?' required':''))).join('')+
        '<label>探索范围<select id="cfg-scope">'+[['','未设置'],['project','项目主题'],['open','开放主题']].map(([k,v])=>'<option value="'+k+'" '+(k===(c.research_scope||'')?'selected':'')+'>'+v+'</option>').join('')+'</select></label>'+
        '<label class="check"><input type="checkbox" id="cfg-cycle-edit" '+(c.cycle_edits?'checked':'')+'>允许在周期内编辑独立工作树</label>'+
        '<div id="dlg-error" class="error" role="alert"></div><div class="modal-actions"><button class="primary">保存配置</button></div></form>');
}
async function saveConfig(){
    const data={research_scope:$('cfg-scope').value||null,allow_cycle_edits:$('cfg-cycle-edit').checked};
    for(const [k,,type] of configFields){const val=$('cfg-'+k).value.trim();data[k]=type==='number'?(val===''?null:Number(val)):val;}
    await request('settings',data);dismiss();notify('项目配置已生效');
}

let roomData=null,roomViewKey='',roomTeamKey='',roomRequest=null,roomLimit=60,roomDraft='',roomTarget='*';
let roomError='',roomSource='auto',roomDelay=0,roomPasses=1,hiddenView=false;
const sourceNames={auto:'自动识别',off:'关闭',moltbook:'Moltbook 论坛',github:'GitHub 仓库',web:'网页 / 百科'};
const lookupLabel=k=>({moltbook:'Moltbook',github:'GitHub',web:'网页'})[k]||'';
function refsFor(job){
    if(!job?.sources?.length)return '';
    const list=job.sources.map((s,i)=>{
        let url;try{url=new URL(s.url);}catch{return '';}
        if(url.protocol!=='https:'||url.username||url.password)return '';
        return '<a href="'+esc(url.href)+'" target="_blank" rel="noopener noreferrer">['+(i+1)+'] '+esc(s.title||url.hostname)+'</a>';
    }).join('');
    return '<details class="citations"><summary>'+esc(lookupLabel(job.lookup))+' · '+job.sources.length+' 条来源 · '+esc(clock(job.sources[0].retrieved))+'</summary>'+list+'</details>';
}
function roomHistoryActions(){
    if(!roomData)return;
    const box=$('room-history');if(!box)return;
    box.innerHTML='<button class="flat" type="button" data-room-switch>'+(hiddenView?'返回会话':'已隐藏 '+Number(roomData.hiddenCount||0))+'</button>'+
    (roomData.total?'<button type="button" class="flat" data-room-clear>'+(hiddenView?'全部恢复':'清空显示')+'</button>':'');
}
function roomFilter(flag){
    hiddenView=flag;roomLimit=60;roomViewKey='';roomData=null;
    if($('room-feed'))delete $('room-feed').dataset.loaded;
    return Promise.resolve(roomRequest).then(()=>refreshRoom());
}
function roomQuick(){
    const box=$('room-message');
    if(!box)return;
    if(box.value.trim()){notify('草稿已保留。清空输入框后可填入示例。');return;}
    if(policy.network===false){notify('请在会话设置开启联网检索');return;}
    roomMode='discussion';roomSchedule='parallel';roomSource='moltbook';roomDelay=1;roomTarget='*';roomPasses=1;loadAnswers();answerPrefs.clear();
    box.value=roomDraft='各自查询 Moltbook 论坛的信息，1 分钟后发总结。';
    $('room-target').value='*';$('room-delay').value=1;syncRoomOptions();box.focus();
}
function roomInfo(item){
    if(item.kind==='timer')return '定时任务';
    if(item.kind==='progress')return '检索进展';
    if(item.kind==='snapshot')return '任务快照';
    return [item.kind==='error'?'未完成':'',item.due&&item.kind==='reply'?'定时总结':'',historyLabel(item)].filter(Boolean).join(' · ')||roomKinds[item.kind]||'会话';
}
function showCountdown(){
    for(const el of document.querySelectorAll('[data-countdown]')){
        const left=Math.max(0,Number(el.dataset.countdown)-Math.floor(Date.now()/1000));
        el.textContent=left?'剩余 '+Math.floor(left/60)+' 分 '+(left%60)+' 秒':(db?.state.mode==='ready'?'已到时，等待结果':'已到时，待恢复');
    }
}
setInterval(showCountdown,1000);

const roomKinds={user:'话题',reply:'成员发言',snapshot:'任务快照',report:'统筹汇报',error:'未完成'};

function roomPage(){
    roomTeamKey='';
    return '<div id="room-pane" class="room-layout"><section class="panel room-thread">'+
      head('team','会话记录','<div class="room-actions"><span id="room-count" class="meta"></span><div id="room-history"></div></div>')+
      '<div class="error" id="room-error" role="status"></div><div id="room-feed" role="log" aria-live="off"></div>'+
      '<div id="room-pending" role="status" class="meta"></div>'+
      '<form id="room-compose"><div class="room-options">'+
      optionField('room-mode','会话模式',modeNames,roomMode)+optionField('room-plan','运行方式',scheduleNames,roomSchedule)+
      '<label>发给<select id="room-target" required></select></label></div>'+
      '<div class="room-options room-toolset">'+optionField('room-source','联网检索',sourceNames,roomSource)+
      '<label>定时总结（分钟后）<input id="room-delay" type="number" value="'+Number(roomDelay)+'" min="0" max="1440" step="1" required></label>'+
      optionField('room-passes','统一回答次数',{'1':'1 次','2':'2 次','3':'3 次','4':'4 次','custom':'已分别设置'},String(roomPasses))+'</div>'+
      '<div id="room-answers"></div><div class="meta" id="room-hint"></div>'+
      '<textarea id="room-message" rows="3" aria-label="消息内容" maxlength="8000" required placeholder="输入消息…">'+esc(roomDraft)+'</textarea>'+
      '<div class="room-sendrow"><label class="check" id="room-read-access"><input type="checkbox" id="room-read">本次允许 API 读取项目文本</label><label class="check" id="room-access"><input type="checkbox" id="room-edit">允许编辑独立工作树</label>'+
      '<button type="submit" class="primary">'+ico('send')+'<span id="room-send-label">发送</span></button></div></form></section>'+
      '<aside class="panel room-report">'+head('clock','进度汇报')+
      '<div id="room-timing" class="room-timing"></div><div class="actions">'+
      '<button class="outline" data-room-settings>会话设置</button><button class="outline" data-room-report>立即汇报</button></div>'+
      '<p class="copy">开启后由本机服务定时记录。时段内有任务活动时，统筹会结合任务状态和最近的 CLI 输出发言。</p>'+
      '<div class="room-work"><h3>联网与定时</h3><p class="copy">填 0 时自动识别“1 分钟后发总结”。填写正数可指定时间。保持启动窗口运行，关闭网页也会按时投递。</p>'+
      '<button class="outline" type="button" data-room-example>填入 Moltbook 一分钟示例</button><p class="copy">Moltbook 默认读取新帖。用「关键词」限定主题。网页模式可读取公开 HTTPS 页面或查询百科。</p>'+go('flow','打开节点工作流')+'</div>'+
      '<h3 class="room-members-title">会话成员</h3><div id="room-members"></div></aside></div>';
}
function paintRoom(){
    if(page!=='room'||!$('room-pane')||!db)return;
    const team=orderedTeam(db.state.team),teamKey=JSON.stringify(team);
    if(teamKey!==roomTeamKey){
        roomTeamKey=teamKey;
        const target=$('room-target');
        target.innerHTML='<option value="*">全体成员</option>'+team.map(m=>'<option value="'+esc(m.id)+'">'+esc(mention(m.name))+'</option>').join('');
        if(roomTarget!=='*'&&!team.some(m=>m.id===roomTarget)){
            target.innerHTML+='<option value="" disabled>请重新选择成员</option>';
            roomTarget='';
        }
        target.value=roomTarget;
        $('room-members').innerHTML=team.map(m=>'<div class="room-member"><b>'+esc(mention(m.name))+'</b><small>'+esc(stageOf(m)+' · '+label[m.engine])+'</small></div>').join('');
    }
    syncRoomOptions();
    $('room-error').textContent=roomError||roomData?.error||'';
    const failed=!roomData?.policy||!!roomError;
    $('room-compose').querySelector('button[type=submit]').disabled=failed||sending||!roomTarget;
    for(const el of document.querySelectorAll('[data-room-settings],[data-room-report]'))el.disabled=failed;
    if(!roomData){
        $('room-feed').innerHTML='<p class="empty">'+(roomError?'会话服务暂不可用':'正在读取会话…')+'</p>';return;
    }
    const jobs=new Map(db.state.jobs.map(j=>[j.id,j]));
    const key=JSON.stringify([roomData,roomLimit,teamKey,db.state.mode,roomData.pending.map(t=>jobs.get(t.job)?.status)]);
    if(roomViewKey===key)return;roomViewKey=key;
    const items=roomData.items,feed=$('room-feed'),oldHeight=feed.scrollHeight,oldTop=feed.scrollTop;
    const atEnd=!feed.dataset.loaded || oldHeight-oldTop-feed.clientHeight<45;
    const expanded=Number(feed.dataset.limit||0)>0&&roomLimit>Number(feed.dataset.limit);
    const kind=roomInfo;
    roomHistoryActions();
    const total=roomData.total??items.length;
    const visible=items.slice(-roomLimit);
    $('room-count').textContent=(hiddenView?'已隐藏 · ':'')+total+' 条记录';
    feed.innerHTML=(total>roomLimit?'<button class="flat room-older" data-room-older>查看更早记录</button>':'')+
        (visible.length?visible.map(item=>'<article class="room-item '+(item.kind==='user'?'room-user':item.kind==='report'?'room-lead':item.kind==='snapshot'?'room-snapshot':'')+'">'+
        '<div class="room-byline"><strong>'+esc(item.author)+'</strong><span>'+esc(kind(item)+(item.audience?' · '+item.audience:''))+'</span><time>'+esc(dateTime(item.time))+'</time></div>'+
        '<div class="room-text">'+(item.kind==='snapshot'?esc(item.text).replace(/^#(\d+)(?= )/gm,'<button class="room-job" data-job="$1">#$1</button>'):esc(item.text))+'</div>'+
        (item.job?refsFor(jobs.get(item.job)):'')+
        '<div class="room-item-foot">'+(item.job?'<button class="flat" data-job="'+Number(item.job)+'">查看任务 #'+Number(item.job)+'</button>':'')+
        (item.kind==='reply'&&item.job&&!hiddenView?'<button class="flat" data-room-next="'+Number(item.job)+'">继续追问</button>':'')+
        '<button class="flat" data-room-hide="'+Number(item.id)+'">'+(hiddenView?'恢复显示':'隐藏')+'</button></div></article>').join(''):
        hiddenView?'<p class="empty">没有已隐藏的记录。隐藏只改变显示，不影响任务和历史上下文。</p>':
        '<div class="room-empty">'+ico('team')+'<strong>还没有会话记录</strong><p>发起一个话题，或点「立即汇报」查看当前进度。</p></div>');
    feed.scrollTop=expanded?oldTop+feed.scrollHeight-oldHeight:atEnd?feed.scrollHeight:oldTop;
    feed.dataset.loaded='yes';feed.dataset.limit=String(roomLimit);
    paintPending(roomData.pending,jobs);
    showCountdown();
    $('room-timing').innerHTML='<strong>'+(roomData.enabled?'每 '+Number(roomData.minutes)+' 分钟':'手动汇报')+'</strong><small>'+
        (roomData.enabled?'下次汇报 '+esc(dateTime(roomData.next)):'定时汇报已关闭')+'</small>';
}
async function refreshRoom(){
    if(!db)return;
    if(roomRequest)return roomRequest;
    roomRequest=(async()=>{
        try{const filter=hiddenView;const updated=await request('room?limit='+roomLimit+'&hidden='+filter+'&revision='+encodeURIComponent(roomData?.token||''));if(updated&&filter===hiddenView)roomData=updated;roomError='';}
        catch(e){roomError='读取会话失败。'+e.message;}
        updatePolicy();
        paintRoom();
    })().finally(()=>{roomRequest=null;});
    return roomRequest;
}
const roomRetries=new Map();
async function roomCommand(action,body){
    const key=action+' '+JSON.stringify(body);
    let id=roomRetries.get(key);
    if(!id){id=crypto.randomUUID();roomRetries.set(key,id);}
    await request('room/'+action,{...body,requestId:id});
    roomRetries.delete(key);
    if(roomRequest)await roomRequest;
    await refreshRoom();
}
function roomSettings(){
    if(!roomData?.policy||roomError)return;
    const p=roomData.policy;
    modal('会话、权限与自动化','<form class="inputs" id="room-schedule">'+
        optionField('policy-mode','默认会话模式',modeNames,p.mode)+
        optionField('policy-plan','默认运行方式',scheduleNames,p.schedule)+
        '<p class="copy">按序并行会等待同号成员全部完成，再运行下一个数字。所有模式均受本机并发上限约束。</p>'+
        optionField('policy-permission','手动任务权限',permissionNames,p.permission)+
        '<p class="copy">适用于任务中心、会话任务、项目总览和运行控制。自动迭代的编辑权限请在「自动运行配置」中单独设置。</p>'+
        policyCheck('policy-network','允许会话与节点工作流联网检索',p.network!==false)+
        '<p class="copy">讨论和只读任务均可检索，与编辑权限独立。按需将公开检索词发给来源，并将摘录交给所选模型。模型接口、论坛页和自动探索另行配置。</p>'+
        policyCheck('policy-read','允许在只读任务中单次授权 API 读取项目文件',p.curlRead)+
        '<p class="copy">开放后还需在会话或节点工作流勾选。本机将所选项目的目录和读取的文本交给 API，限 8 轮。只读无需 Git，讨论不读取项目。</p>'+
        policyCheck('policy-curl','允许 API（curl）通过本地代理编辑独立工作树',p.curlWrite)+
        '<p class="copy">已授权任务可将选取的文本发给配置的 API，每项最多请求 8 次。需有 Git 提交，改动保存在独立工作树。关闭后仍可联网，但不写文件。</p>'+
        policyCheck('policy-follow','允许讨论中的成员通过 @ 继续交流',p.followups)+
        '<label class="check"><input type="checkbox" id="room-enabled" '+(roomData.enabled?'checked':'')+'>开启定时汇报</label>'+
        inputField('room-minutes','汇报间隔（分钟）',roomData.minutes,'type="number" min="1" max="1440" step="1" required')+
        '<p class="copy">本机服务运行期间，关闭网页也会继续汇报。成员发言计入现有模型用量。</p>'+
        '<div class="error" id="dlg-error" role="alert"></div><div class="modal-actions"><button class="primary" type="submit">保存设置</button></div></form>');
}

const modeNames={discussion:'自由讨论',task:'任务'};
const scheduleNames={staged:'按序并行',parallel:'全员并行',serial:'逐个运行'};
const permissionNames={read:'只读',ask:'每次勾选授权',worktree:'默认允许编辑独立工作树'};
let roomRead=false;
let policy=null,roomMode='discussion',roomSchedule='staged',roomEdit=false;
const canEdit=()=>['ask','worktree'].includes(policy?.permission);
const defaultEdit=()=>policy?.permission==='worktree';

function applyPolicy(next){
    if(!next)return;
    const old=policy;
    policy=next;
    if(!next.curlRead)roomRead=false;
    if(next.mode!==old?.mode)roomMode=next.mode;
    if(next.schedule!==old?.schedule)roomSchedule=next.schedule;
    if(next.permission!==old?.permission){
        edit=defaultEdit();
        roomEdit=defaultEdit();
    }
}
function updatePolicy(){
    applyPolicy(roomData?.policy);
    const panel=$('policy-panel');
    if(panel){
        const key=JSON.stringify([policy,roomData?.minutes,roomData?.enabled,roomError]);
        if(panel.dataset.key!==key){
            panel.innerHTML=policySummary();
            panel.dataset.key=key;
        }
    }
}
function policyPanel(){
    return '<section class="panel wide" id="policy-panel">'+policySummary()+'</section>';
}
function policySummary(){
    const ready=roomData?.policy&&!roomError;
    return head('settings','会话与权限','<button class="outline" data-room-settings '+(ready?'':'disabled')+'>编辑设置</button>')+
        (ready?'<div class="policy-grid">'+
        settingRow('默认会话',modeNames[policy.mode]+' · '+scheduleNames[policy.schedule])+
        settingRow('手动任务',permissionNames[policy.permission])+
        settingRow('联网检索',policy.network?'按需开启':'已禁用')+settingRow('API 只读工具',policy.curlRead?'每次单独授权':'关闭')+settingRow('API 编辑工具',policy.curlWrite?'授权后可编辑':'不写文件')+
        settingRow('讨论追问',policy.followups?'允许':'关闭')+
        settingRow('进度汇报',roomData.enabled?'每 '+roomData.minutes+' 分钟':'手动汇报')+
        '<div class="actions"><button class="outline" data-room-report>立即汇报</button>'+go('room','查看会话')+'</div></div>':
        '<p class="meta">'+esc(roomError||'正在读取会话设置…')+'</p>');
}
function optionField(id,title,names,value){
    return '<label>'+title+'<select id="'+id+'">'+Object.entries(names).map(([key,name])=>'<option value="'+key+'" '+(value===key?'selected':'')+'>'+name+'</option>').join('')+'</select></label>';
}
function policyCheck(id,title,value){
    return '<label class="check"><input type="checkbox" id="'+id+'" '+(value?'checked':'')+'>'+title+'</label>';
}
function policyFromForm(){
    return {mode:$('policy-mode').value,schedule:$('policy-plan').value,permission:$('policy-permission').value,
        network:$('policy-network').checked,curlRead:$('policy-read').checked,curlWrite:$('policy-curl').checked,followups:$('policy-follow').checked};
}
function manualPermission(){
    return (canEdit()?policyCheck('edit-mode','允许编辑独立工作树',edit):'<span class="meta">手动任务只读</span>')+
        '<span class="meta">API（curl）'+(canEdit()&&policy.curlWrite?'授权后可编辑':'不写文件')+'</span>';
}
function changeRoomOptions(el){
    if(el.dataset.answers){
        for(const m of roomRecipients())if(!answerPrefs.has(m.id))answerPrefs.set(m.id,roomPasses);
        answerPrefs.set(el.dataset.answers,Number(el.value));
        rememberAnswers();syncRoomOptions();return;
    }
    switch(el.id){
        case 'room-target':roomRead=false;roomTarget=el.value;paintRoom();return;
        case 'room-mode':roomRead=false;roomMode=el.value;roomEdit=defaultEdit();break;
        case 'room-plan':roomSchedule=el.value;break;
        case 'room-read':roomRead=el.checked;break;
        case 'room-edit':roomRead=false;roomEdit=el.checked;break;
        case 'room-source':roomSource=el.value;break;
        case 'room-delay':roomDelay=Number(el.value);break;
        case 'room-passes':
            if(el.value==='custom')return;
            roomPasses=Number(el.value);
            for(const m of roomRecipients())answerPrefs.delete(m.id);
            rememberAnswers();break;
        default:return;
    }
    syncRoomOptions();
}
function syncRoomOptions(){
    const task=roomMode==='task',single=roomTarget!=='*';
    $('room-mode').value=roomMode;
    $('room-plan').value=roomSchedule;
    $('room-plan').disabled=single;
    $('room-source').disabled=policy?.network===false;
    $('room-source').value=policy?.network===false?'off':roomSource;
    $('room-passes').disabled=task;
    const {custom,total}=replyPlan();
    $('room-passes').querySelector('[value=custom]').disabled=true;
    $('room-passes').value=task?'1':custom?'custom':String(roomPasses);
    drawAnswers();
    const members=db.state.team.filter(m=>!single||m.id===roomTarget);
    const editAllowed=task&&canEdit()&&(policy?.curlWrite||members.some(m=>m.engine!=='Api'));
    $('room-access').hidden=!editAllowed;
    $('room-edit').checked=editAllowed&&roomEdit;
    const readAllowed=task&&policy?.curlRead&&!$('room-edit').checked&&members.some(m=>m.engine==='Api');
    $('room-read-access').hidden=!readAllowed;
    $('room-read').checked=!!(readAllowed&&roomRead);
    $('room-send-label').textContent=task?'发送任务':'发送消息';
    const plan=single?'仅发送给所选成员。':{
        staged:'从小到大执行，同号并行，上一组完成后再继续。',
        parallel:'全员并行运行，实际并发数受本机上限约束。',
        serial:'按数字从小到大，每次运行一人。'
    }[roomSchedule];
    const editing=roomEdit&&canEdit()&&(policy.curlWrite||db.state.team.some(m=>(!single||m.id===roomTarget)&&m.engine!=='Api'));
    const access=task?((editing?'允许编辑独立工作树。':'本次只读。')+
        (policy?.curlWrite&&roomEdit&&canEdit()?'API 可使用本地文件工具。':$('room-read').checked?'本轮 API 可读取项目文本。':members.some(m=>m.engine==='Api')?(policy.curlRead&&!editing?'勾选下方选项可授权读取项目文本。':policy.curlWrite?'本轮未授权 API 编辑。':'API 文件权限请在会话设置中开启。'):'')):
        '自由讨论，不受职位限制，不执行任务。'+(!single&&!custom&&policy?.followups?'可通过 @ 追问。':'');
    const cap=db.settings.daily_reported_usd_limit?1:db.settings.max_parallel_tasks;
    const bound=single||roomSchedule==='serial'?'':' 本机最多同时运行 '+cap+' 项。';
    const source=policy?.network===false?'联网权限已关闭。':roomSource==='off'?'本轮关闭检索。':roomSource==='auto'?'按提问自动检索。':'使用 '+sourceNames[roomSource]+'。';
    const extra=custom&&!task?(total?'本次按设定次数回答，不自动追问。':'请至少让一位成员回答。'):roomPasses>1&&!task?'每人发言 '+roomPasses+' 轮，逐轮计费。':'';
    $('room-hint').textContent=access+source+plan+bound+extra;
}
function historyLabel(t){
    if(t.kind==='report')return '进度汇报';
    return [modeNames[t.mode],t.passes>1&&t.pass?'第 '+t.pass+' / '+t.passes+' 轮':'',lookupLabel(t.lookup),t.canvas?'节点工作流':t.single?'单人':scheduleNames[t.schedule],t.round?'批次 '+String(t.round).slice(0,8):'',
        t.stage>0?(t.canvas?'层级 ':'顺序 ')+t.stage:'',t.mode==='task'&&typeof t.edit==='boolean'?(t.edit?'已授权编辑':'只读'):''].filter(Boolean).join(' · ');
}
function paintPending(turns,jobs){
    const groups=new Map();
    for(const turn of turns){
        const status=turn.status||jobs.get(turn.job)?.status;
        const key=historyLabel(turn)||'进度汇报';
        if(!groups.has(key))groups.set(key,[]);
        const name=getMember(turn.member)?.name||turn.member;
        groups.get(key).push('<span class="'+(status==='running'?'busy':'')+'">'+esc(name)+' · '+esc(label[status]||'等待中')+'</span>');
    }
    const timers=new Map(turns.filter(t=>t.due).map(t=>[t.round,t.due]));
    const clocks=[...timers].map(([key,due])=>'<div class="pending-row timer-row"><b>定时总结 · '+esc(dateTime(due))+'</b><span data-countdown="'+Number(due)+'"></span><button type="button" class="flat" data-room-cancel="'+esc(key)+'">取消批次</button></div>').join('');
    $('room-pending').innerHTML=clocks+(db.state.mode!=='ready'?'<div class="actions">调度已暂停，消息将排队。'+btn('resume','outline','恢复派单')+'</div>':'')+
        Array.from(groups,([key,people])=>'<div class="pending-row"><b>'+esc(key)+'</b>'+people.join('')+'</div>').join('');
}
// Preferences are scoped to this project and browser. Single follow-ups and
// one-click examples can still opt back into just one reply.
let answerPrefs=null;
const answerKey=()=> 'evoagent.answers.v1:'+db.root;
function loadAnswers(){
    if(answerPrefs!==null)return;
    answerPrefs=new Map();
    try {
        const obj=JSON.parse(localStorage.getItem(answerKey())||'{}');
        for(const [id,n] of Object.entries(obj))if(Number.isInteger(n)&&n>=0&&n<=4)answerPrefs.set(id,n);
    }catch{}
}
function rememberAnswers(){
    try{localStorage.setItem(answerKey(),JSON.stringify(Object.fromEntries(answerPrefs)));}
    catch{notify('当前浏览器无法记住设置，本页仍可使用');}
}
function roomRecipients(){
    return orderedTeam(db.state.team).filter(m=>roomTarget==='*'||roomTarget===m.id);
}
function replyPlan(){
    loadAnswers();
    const members=roomRecipients();
    const counts=Object.fromEntries(members.map(m=>[m.id,answerPrefs.get(m.id)??roomPasses]));
    const total=Object.values(counts).reduce((a,b)=>a+b,0);
    return {members,counts,total,custom:members.some(m=>answerPrefs.has(m.id))};
}
function answerBody(){
    if(roomMode!=='discussion')return {passes:1};
    const plan=replyPlan();
    if(!plan.total)throw Error('请至少让一位成员回答');
    return plan.custom?{answerCounts:plan.counts}:{passes:roomPasses};
}
function drawAnswers(){
    const box=$('room-answers'),task=roomMode==='task';
    box.hidden=task;
    if(task)return;
    const {members,counts,total,custom}=replyPlan();
    const key=JSON.stringify([members.map(m=>[m.id,m.name]),counts,custom]);
    if(box.dataset.key===key)return;
    box.dataset.key=key;
    const focusId=document.activeElement?.dataset.answers;
    box.innerHTML='<div class="answer-title"><b>每位 AI 的回答次数</b><span>共 '+total+' 次</span>'+
        '<button type="button" class="flat" id="answers-reset">恢复统一次数</button></div>'+
        '<div class="answer-list">'+members.map(m=>'<label><span title="'+esc(m.name)+'">'+esc(m.name)+'</span>'+
        '<select aria-label="'+esc(m.name)+'的回答次数" data-answers="'+esc(m.id)+'">'+[0,1,2,3,4].map(n=>
        '<option value="'+n+'" '+(n===counts[m.id]?'selected':'')+'>'+(n?n+' 次':'跳过')+'</option>').join('')+'</select></label>').join('')+'</div>';
    if(focusId)Array.from(box.querySelectorAll('select')).find(el=>el.dataset.answers===focusId)?.focus({preventScroll:true});
}
document.addEventListener('click',ev=>{
    if(ev.target.closest('#answers-reset')){
        for(const m of roomRecipients())answerPrefs.delete(m.id);
        rememberAnswers();syncRoomOptions();
    }
    if(ev.target.closest('#sys-refresh'))updateSystem(true);
});

// Sample separately from the project revision and leave the rest of the page
// untouched. An unavailable reading is displayed as unknown, never zero.
let sysData=null,sysReading=false,sysLast=0,sysFailure='',sysDisk='',sysHistory=[];
const diskSize=n=>!Number.isFinite(n)?'—':(n/1073741824).toFixed(1)+' GB';
const sysGlyph={
 cpu:'<rect x="5" y="5" width="14" height="14" rx="3"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3"/>',
 memory:'<rect x="2" y="5" width="20" height="13" rx="2"/><path d="M3 14h18M6 9v2m4-2v2m4-2v2m4-2v2M6 18v2m4-2v2m4-2v2m4-2v2"/>',
 disk:'<rect x="2" y="12" width="20" height="8" rx="3"/><path d="m2 14 3-9q.4-1 2-1h10q1.6 0 2 1l3 9M6 16h.3m3.7 0h.3"/>'
};
function sysCard(type,title,details,percent,extra=''){
    const value=Number.isFinite(percent)?Math.max(0,Math.min(100,percent)):null;
    const percentText=value===null?'—':value.toFixed(1)+'%';
    return '<div class="sys-card sys-'+type+'"><div class="sys-title"><svg class="ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round">'+sysGlyph[type]+'</svg>'+esc(title)+extra+
        '</div><div class="sys-value"><strong>'+percentText+'</strong>'+ (type==='cpu'?trend():'')+'</div><div class="sys-meter"><i style="width:'+(value??0)+'%"></i></div>'+
        '<div class="sys-detail">'+esc(details)+'</div></div>';
}
function trend(){
    if(sysHistory.length<2)return '';
    return '<svg class="sys-trend" viewBox="0 0 108 32" aria-label="CPU 近期使用率"><polyline points="'+sysHistory.map((p,i)=>(2+104*i/(sysHistory.length-1))+','+(30-p*.28)).join(' ')+'" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/></svg>';
}
function systemPanel(){
    return '<section class="panel wide" id="system-panel">'+head('run','系统运行信息','<div class="sys-actions"><span id="sys-time"></span><button class="outline" type="button" id="sys-refresh">刷新</button></div>')+'<div id="sys-cards"></div></section>';
}
function paintSystem(){
    if(!$('sys-cards'))return;
    const d=sysData,c=d?.cpu,disks=d?.disks||[];
    const disk=disks.find(v=>v.label===sysDisk)||disks[0];
    if(disk)sysDisk=disk.label;
    const fallback=d?'暂无数据':'正在读取…';
    const info=v=>v?'已用 '+diskSize(v.used)+' · 可用 '+diskSize(v.free)+' / 共 '+diskSize(v.total):fallback;
    const pct=v=>v?.total?100*v.used/v.total:null;
    const choose=disks.length>1?'<select aria-label="选择磁盘" id="sys-disk">'+disks.map(v=>'<option '+(v.label===sysDisk?'selected':'')+' value="'+esc(v.label)+'">'+esc(v.label)+(v.project?' 项目盘':'')+'</option>').join('')+'</select>':'';
    if(document.activeElement?.id!=='sys-disk')$('sys-cards').innerHTML=
        sysCard('cpu','CPU 使用率',c?.logical?c.logical+' 个逻辑处理器 · 全系统':fallback,c?.percent)+
        sysCard('memory','物理内存',info(d?.memory),pct(d?.memory))+
        sysCard('disk','存储'+(!choose&&disk?' · '+disk.label:''),info(disk),pct(disk),choose);
    $('sys-refresh').disabled=sysReading;
    $('sys-time').textContent=sysFailure?sysFailure+(d?' · 上次 '+clock(d.sampledAt):''):d?clock(d.sampledAt)+' 更新 · 每 3 秒刷新':'采样中…';
}
async function updateSystem(force=false){
    if(page!=='settings'||!$('system-panel')||document.hidden)return;
    if(sysReading||(!force&&Date.now()-sysLast<2900)){paintSystem();return;}
    sysLast=Date.now();sysReading=true;paintSystem();
    try{
        sysData=await request('system');
        if(Number.isFinite(sysData?.cpu?.percent))sysHistory=[...sysHistory.slice(-19),sysData.cpu.percent];
        sysFailure='';
    }catch{sysFailure='读取失败，请检查本机服务';}
    finally{sysReading=false;paintSystem();}
}
document.addEventListener('change',e=>{if(e.target.id==='sys-disk'){sysDisk=e.target.value;e.target.blur();paintSystem();}});
setInterval(()=>{if(Date.now()-sysLast>=2900)updateSystem();},500);
document.addEventListener('visibilitychange',()=>{if(!document.hidden)updateSystem(true)});
