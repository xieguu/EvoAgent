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
