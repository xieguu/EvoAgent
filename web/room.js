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

const roomKinds={user:'话题',reply:'成员发言',snapshot:'任务快照',report:'统筹汇报',error:'未完成'};

function roomPage(){
    roomTeamKey='';
    roomViewKey='';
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
    // The server token includes revision, history limit and hidden mode.
    // Only index the jobs when either side of the view has changed.
    const key=roomData.token+'|'+db.state.revision+'|'+roomLimit;
    if(roomViewKey===key)return;
    roomViewKey=key;
    const jobs=new Map(db.state.jobs.map(j=>[j.id,j]));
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
        const filter=hiddenView;
        const limit=roomLimit;
        try{
            const query=new URLSearchParams({limit,hidden:filter,revision:roomData?.token||''});
            const updated=await request('room?'+query);
            if(filter!==hiddenView||limit!==roomLimit)return;
            if(!updated&&!roomError)return;
            if(updated)roomData=updated;
            roomError='';
        }catch(e){
            if(filter!==hiddenView||limit!==roomLimit)return;
            roomError='读取会话失败。'+e.message;
        }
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
});
