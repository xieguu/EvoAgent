const methods=['Codex','Claude','Agy','Api'];
function inputField(id,title,value='',attrs=''){
    return '<label>'+esc(title)+'<input id="'+id+'" value="'+esc(value??'')+'" '+attrs+'></label>';
}
function settingsPage(){
    const c=db.settings;
    const members=orderedTeam(db.state.team).map(m=>'<div class="setting member-setting"><div><strong>'+esc(mention(m.name))+
        '</strong><div class="meta">'+esc(memberInfo(m))+' · '+esc(label[m.engine])+' · '+esc(effectiveMethod(m.engine,m.profile).model||'CLI 默认模型')+
        '</div></div><div class="actions"><button class="outline" data-rename="'+esc(m.id)+'">编辑成员</button>'+
        '<button class="outline" data-probe="'+esc(m.id)+'">测试响应</button></div></div>').join('');
    return pageHead('系统设置','统筹与执行成员都可以单独设置模型和调用方式。')+
        '<div class="pagegrid"><section class="panel wide">'+head('team','团队成员','<button class="outline" data-add>添加成员</button>')+members+
        '<p class="copy">成员配置和任务结果保存在项目目录中的 @成员名 文件夹。</p></section>'+
        '<section class="panel">'+head('settings','本机配置','<button class="outline" data-config>编辑配置</button>')+
        settingRow('程序版本',db.version)+settingRow('项目目录',db.root)+settingRow('并发上限',c.daily_reported_usd_limit?'1（费用逐项结算）':c.max_parallel_tasks)+
        settingRow('单项超时',c.timeout+' 秒')+'</section><section class="panel">'+head('cycle','自动运行配置','<button class="outline" data-config>编辑配置</button>')+
        scheduleRow()+settingRow('迭代目标',c.iteration_goal||'待设置')+settingRow('探索关键词',c.research_query||'待设置')+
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
    const stage=m?.id==='lead-1'?'<p class="meta">统筹负责规划、派单和汇总。</p>':inputField('member-stage','执行顺序',m?.stage??1,'type="number" min="1" max="999" required');
    modal(m?'编辑成员':'添加成员','<form class="inputs" id="member-form" data-id="'+esc(id||'')+'">'+
        inputField('member-name','成员名称',m?.name,'required maxlength="64"')+inputField('member-position','职位 / 职责',m?.position||'项目成员','required maxlength="80"')+stage+method+
        '<div data-for="Codex Claude Agy">'+inputField('call-entry','调用入口',p.entry,'placeholder="自动识别，或填写程序的完整路径"')+'</div>'+
        inputField('call-model','模型名称',p.model,'placeholder="CLI 留空使用本机默认模型"')+
        '<div class="model-fields" data-for="Codex">'+inputField('call-provider','模型提供方',p.provider,'placeholder="例如 agentrouter"')+
        inputField('call-effort','推理强度',p.effort,'placeholder="例如 high、xhigh、max，由模型决定"')+
        '<details><summary>从 Codex 启动命令提取参数</summary><label>现有命令<textarea id="import-command" rows="2" placeholder="codex.cmd -c model_provider=&quot;agentrouter&quot; -m gpt-6.2-sol -c model_reasoning_effort=&quot;max&quot;"></textarea></label>'+
        '<button type="button" class="outline" data-import-command>提取入口和模型参数</button><p class="copy" id="import-note">任务权限由只读或独立工作树模式决定。</p></details></div>'+
        '<div class="model-fields" data-for="Api">'+'<label>请求协议<select id="call-protocol">'+Object.entries(protocols).map(([k,[t]])=>'<option value="'+k+'">'+t+'</option>').join('')+'</select></label>'+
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
    return request('member',{id:form.dataset.id||null,name:val('member-name'),position:val('member-position'),
        stage:$('member-stage')?Number(val('member-stage')):null,engine:method,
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
    return pageHead('模型测试','发送一次简短的真实请求，检查当前配置能否收到模型回复。测试计入用量。')+roomTabs(false)+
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
let roomError='';
const roomKinds={user:'话题',reply:'成员发言',snapshot:'任务快照',report:'统筹汇报',error:'未完成'};

function roomTabs(active){
    return '<div class="room-tabs" aria-label="模型测试视图">'+
        '<button data-page="tests" '+(!active?'aria-current="page"':'')+'>'+ico('run')+'测试响应</button>'+
        '<button data-page="room" '+(active?'aria-current="page"':'')+'>'+ico('team')+'共有会话</button></div>';
}
function roomPage(){
    roomTeamKey='';
    return pageHead('共有会话','在同一处讨论项目，跟进成员任务和命令行进度。')+roomTabs(true)+
      '<div id="room-pane" class="room-layout"><section class="panel room-thread">'+
      head('team','会话记录','<span id="room-count" class="meta"></span>')+
      '<div class="error" id="room-error" role="status"></div><div id="room-feed" role="log" aria-live="off"></div>'+
      '<div id="room-pending" role="status" class="meta"></div>'+
      '<form id="room-compose"><label for="room-message">发起讨论</label>'+
      '<textarea id="room-message" rows="3" maxlength="2000" required placeholder="例如：小羽的接口检查完成了吗？请阿澈补充测试进度。">'+esc(roomDraft)+'</textarea>'+
      '<div class="room-sendrow"><label>发给 <select id="room-target"></select></label>'+
      '<button type="submit" class="primary">'+ico('send')+'发送</button></div></form></section>'+
      '<aside class="panel room-report">'+head('clock','进度汇报')+
      '<div id="room-timing" class="room-timing"></div><div class="actions">'+
      '<button class="outline" data-room-settings>汇报设置</button><button class="outline" data-room-report>立即汇报</button></div>'+
      '<p class="copy">开启后由本机服务定时记录。时段内有任务活动时，统筹会结合任务状态和最近的 CLI 输出发言。</p>'+
      '<h3 class="room-members-title">会话成员</h3><div id="room-members"></div></aside></div>';
}
function paintRoom(){
    if(page!=='room'||!$('room-pane')||!db)return;
    const team=orderedTeam(db.state.team),teamKey=JSON.stringify(team);
    if(teamKey!==roomTeamKey){
        roomTeamKey=teamKey;
        const target=$('room-target');
        target.innerHTML='<option value="*">全体成员 · 依次讨论</option>'+team.map(m=>'<option value="'+esc(m.id)+'">'+esc(mention(m.name))+'</option>').join('');
        target.value=team.some(m=>m.id===roomTarget)?roomTarget:'*';roomTarget=target.value;
        $('room-members').innerHTML=team.map(m=>'<div class="room-member"><b>'+esc(mention(m.name))+'</b><small>'+esc(m.id==='lead-1'?'统筹 · '+label[m.engine]:label[m.engine])+'</small></div>').join('');
    }
    $('room-error').textContent=roomError||roomData?.error||'';
    const failed=!roomData||!!roomError;
    $('room-compose').querySelector('button').disabled=failed||sending;
    for(const el of document.querySelectorAll('[data-room-settings],[data-room-report]'))el.disabled=failed;
    if(!roomData){
        $('room-feed').innerHTML='<p class="empty">'+(roomError?'会话服务暂不可用':'正在读取会话…')+'</p>';return;
    }
    const key=JSON.stringify([roomData,roomLimit,teamKey,db.state.mode,roomData.pending.map(t=>db.state.jobs.find(j=>j.id===t.job)?.status)]);
    if(roomViewKey===key)return;roomViewKey=key;
    const items=roomData.items,feed=$('room-feed'),oldHeight=feed.scrollHeight,oldTop=feed.scrollTop;
    const atEnd=!feed.dataset.loaded || oldHeight-oldTop-feed.clientHeight<45;
    const expanded=Number(feed.dataset.limit||0)>0&&roomLimit>Number(feed.dataset.limit);
    const kind=item=>roomKinds[item.kind]||'会话';
    const total=roomData.total??items.length;
    const visible=items.slice(-roomLimit);
    $('room-count').textContent=total+' 条记录';
    feed.innerHTML=(total>roomLimit?'<button class="flat room-older" data-room-older>查看更早记录</button>':'')+
        (visible.length?visible.map(item=>'<article class="room-item '+(item.kind==='user'?'room-user':item.kind==='report'?'room-lead':item.kind==='snapshot'?'room-snapshot':'')+'">'+
        '<div class="room-byline"><strong>'+esc(item.author)+'</strong><span>'+esc(kind(item)+(item.audience?' · '+item.audience:''))+'</span><time>'+esc(dateTime(item.time))+'</time></div>'+
        '<div class="room-text">'+(item.kind==='snapshot'?esc(item.text).replace(/^#(\d+)(?= )/gm,'<button class="room-job" data-job="$1">#$1</button>'):esc(item.text))+'</div>'+
        (item.job?'<button class="flat" data-job="'+Number(item.job)+'">查看任务 #'+Number(item.job)+'</button>':'')+'</article>').join(''):
        '<div class="room-empty">'+ico('team')+'<strong>还没有会话记录</strong><p>发起一个话题，或点「立即汇报」查看当前进度。</p></div>');
    feed.scrollTop=expanded?oldTop+feed.scrollHeight-oldHeight:atEnd?feed.scrollHeight:oldTop;
    feed.dataset.loaded='yes';feed.dataset.limit=String(roomLimit);
    const next=roomData.pending[0],job=next&&db.state.jobs.find(j=>j.id===next.job);
    $('room-pending').textContent=next?(db.state.mode!=='ready'?'调度已暂停 · ':'')+
        (getMember(next.member)?mention(getMember(next.member).name):'成员')+' · '+(label[job?.status]||'等待发言')+
        (roomData.pending.length>1?' · 后续 '+(roomData.pending.length-1)+' 项':''):'';
    $('room-timing').innerHTML='<strong>'+(roomData.enabled?'每 '+Number(roomData.minutes)+' 分钟':'手动汇报')+'</strong><small>'+
        (roomData.enabled?'下次汇报 '+esc(dateTime(roomData.next)):'定时汇报已关闭')+'</small>';
}
async function refreshRoom(){
    if(page!=='room')return;
    if(roomRequest)return roomRequest;
    roomRequest=(async()=>{
        try{const updated=await request('room?limit='+roomLimit+'&revision='+encodeURIComponent(roomData?.token||''));if(updated)roomData=updated;roomError='';}
        catch(e){roomError='读取会话失败。'+e.message;}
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
    if(!roomData)return;
    modal('汇报设置','<form class="inputs" id="room-schedule">'+
        '<label class="check"><input type="checkbox" id="room-enabled" '+(roomData.enabled?'checked':'')+'>开启定时汇报</label>'+
        inputField('room-minutes','汇报间隔（分钟）',roomData.minutes,'type="number" min="1" max="1440" step="1" required')+
        '<p class="copy">本机服务运行期间，关闭网页也会继续汇报。成员发言计入现有模型用量。</p>'+
        '<div class="error" id="dlg-error" role="alert"></div><div class="modal-actions"><button class="primary" type="submit">保存设置</button></div></form>');
}
