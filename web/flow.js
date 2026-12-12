// Canvas coordinates are in world units. Only the viewport is transformed.
// Each saved project canvas is versioned. A running batch owns its own copy
// of job instructions and dependencies, even if this view changes later.
const renderFlow=(()=>{
    const W=224,H=154,DX=326,DY=206;
    let flow, baseline='', undo=[], redo=[], camera={x:0,y:0,z:1};
    let drag=null, pending=null, active='', busy=false, lastTeam='', observer;
    let ask={topic:'',source:'auto',mode:null,edit:false,read:false,delay:'0'};
    let permission=null;
    const templates=()=>db.state.workflows||[];
    const view=()=>$('flow-map');
    const node=id=>flow.nodes.find(n=>n.member===id);
    const chosen=()=>flow.nodes.filter(n=>n.enabled).map(n=>getMember(n.member)).filter(Boolean);
    const rules=()=>db.settings.policy||{};
    const canWrite=()=>ask.mode==='task'&&['worktree','ask'].includes(rules().permission)
        &&chosen().some(m=>rules().curlWrite||!['Api','Lead'].includes(m.engine));
    const memoryKey=()=> 'evoagent.canvas.v1:'+db.root;
    const remember=()=>{try{localStorage.setItem(memoryKey(),flow.id)}catch{}};
    const state=()=>JSON.stringify(flow);
    const changed=()=>baseline!==state();
    const row=id=>Array.from(view().querySelectorAll('[data-node]')).find(el=>el.dataset.node===id);
    const icon=(d)=>`<svg viewBox="0 0 24 24" aria-hidden="true" class="ico" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${d}"/></svg>`;
    const addMark=icon("M12 5v14M5 12h14"), pencil=icon("M4 16l12-12q1-1 2 0l2 2q1 1 0 2L8 20l-5 1zM14 6l4 4"),
        trash=icon("M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7"),
        centerMark=icon('M4 9V4h5m6 0h5v5M4 15v5h5m6 0h5v-5M9 9h6v6H9Z'),
        backMark=icon("M9 5L3 11l6 6M3 11h12q6 0 6 7v1"),
        forwardMark=icon("M15 5l6 6-6 6M21 11H9q-6 0-6 7v1");
    const tool=(act,title,html)=>`<button type="button" class="fc-tool" title="${title}" aria-label="${title}" data-fc="${act}">${html}</button>`;
    const buildNode=(id,x=0,y=0)=>({member:id,x,y,enabled:true,prompt:'',count:1});
    function starter(kind='blank',name='未命名工作流'){
        const team=orderedTeam(db.state.team);
        const f={id:crypto.randomUUID(),name,revision:0,nodes:[],edges:[]};
        if(kind==='blank')return f;
        f.nodes=team.map(m=>buildNode(m.id));
        if(kind==='merge'){
            const lead=team.find(m=>m.id==='lead-1')||team.at(-1);
            for(const m of team){
                const n=f.nodes.find(n=>n.member===m.id);
                if(m===lead)n.prompt='汇总上游观点，给出一份可执行的方案。';
                else {
                    n.prompt=f.edges.length%2?'从观众视角指出问题，提出改进建议。':'提出两个不同的思路，说明理由。';
                    f.edges.push([m.id,lead.id]);
                }
            }
        }else{
            const groups=[...new Set(team.map(m=>m.stage))].map(s=>team.filter(m=>m.stage===s));
            for(let i=1;i<groups.length;i++)for(const a of groups[i-1])for(const b of groups[i])f.edges.push([a.id,b.id]);
        }
        arrange(f);return f;
    }
    function init(){
        let key;try{key=localStorage.getItem(memoryKey())}catch{}
        const saved=templates().find(f=>f.id===key)||templates().at(-1);
        const merge=db.state.team.length>=3&&new Set(db.state.team.map(m=>m.stage)).size===1;
        flow=saved?structuredClone(saved):starter(merge?'merge':'team',merge?'并行讨论与汇总':'团队工作流');
        baseline=state();undo=[];redo=[];active='';pending=null;
    }
    function depth(f){
        const levels=new Map(),rows=new Map();
        while(levels.size<f.nodes.length){
            const before=levels.size;
            for(const n of f.nodes){
                if(levels.has(n.member))continue;
                const ins=f.edges.filter(e=>e[1]===n.member).map(e=>levels.get(e[0]));
                if(ins.some(x=>x==null))continue;
                const level=1+Math.max(0,...ins);
                levels.set(n.member,level);
                if(!rows.has(level))rows.set(level,[]);
                rows.get(level).push(n);
            }
            if(before===levels.size)throw Error('不能连回上游节点，这会形成循环');
        }
        return rows;
    }
    function arrange(f=flow){
        for(const [k,col] of depth(f)){
            col.forEach((n,i)=>{n.x=DX*(k-1);n.y=Math.round(DY*(i-(col.length-1)/2));});
        }
    }
    function checkpoint(old){
        if(old===state())return;
        undo.push(old);if(undo.length>60)undo.shift();redo=[];ask.read=false;
    }
    function change(action,fitAfter=false){
        const old=state();
        try{action();depth(flow);}
        catch(e){flow=JSON.parse(old);throw e}
        checkpoint(old);
        pending=null;paint();if(fitAfter)fit();
    }
    function restore(back){
        const src=back?undo:redo;
        if(!src.length)return;
        (back?redo:undo).push(state());
        flow=JSON.parse(src.pop());active='';pending=null;paint();
    }
    function transform(){
        const {x,y,z}=camera;
        $('flow-plane').style.transform=`translate(${x}px,${y}px) scale(${z})`;
        view().style.backgroundPosition=`${x}px ${y}px`;
        const step=20*z*(z<.55?2:1);
        view().style.backgroundSize=`${step}px ${step}px`;
        $('flow-zoom').textContent=Math.round(z*100)+'%';
    }
    function fit(){
        if(!view())return;
        const r=view().getBoundingClientRect(),a=flow.nodes;
        if(!a.length){camera={x:0,y:0,z:1};transform();return;}
        const left=Math.min(...a.map(n=>n.x)),top=Math.min(...a.map(n=>n.y));
        const width=Math.max(...a.map(n=>n.x))+W-left,height=Math.max(...a.map(n=>n.y))+H-top;
        const z=Math.max(.08,Math.min(1.16,(r.width-80)/width,(r.height-92)/height));
        camera={x:(r.width-width*z)/2-left*z,y:(r.height-height*z)/2-top*z,z};
        transform();
    }
    function zoom(scale,cx,cy){
        const {x,y,z}=camera;
        const nx=cx??view().clientWidth/2,ny=cy??view().clientHeight/2;
        const next=Math.max(.08,Math.min(2.3,z*scale));
        camera={x:nx-(nx-x)*next/z,y:ny-(ny-y)*next/z,z:next};transform();
    }
    function point(e){
        const r=view().getBoundingClientRect();
        return {x:(e.clientX-r.left-camera.x)/camera.z,y:(e.clientY-r.top-camera.y)/camera.z};
    }
    function mount(){
        $('main').innerHTML=`<div id="flow-view">
          <div class="fc-header"><h1>节点工作流</h1>
            <div class="fc-current"><select id="flow-list" aria-label="切换工作流"></select>
            ${tool('rename','重命名',pencil)}<span id="flow-state"></span></div>
            <div class="fc-actions"><button class="outline" id="flow-new" data-fc="new">${addMark}新建工作流</button>
            <button class="outline" data-fc="copy">另存为</button>
            <button class="primary" id="flow-save" data-fc="save">保存画布</button>${tool('remove','删除工作流',trash)}</div>
          </div>
          <div class="fc-grid">
            <section class="panel flow-board">
              <div class="fc-row fc-toolbar">
                <button type="button" class="outline fc-add" id="flow-add" data-fc="add">${addMark}添加节点</button>
                <button type="button" class="flat" data-fc="arrange">${ico('flow')}自动布局</button>
                <div class="fc-tools">${tool('undo','撤销 (Ctrl+Z)',backMark)}${tool('redo','重做 (Ctrl+Y)',forwardMark)}
                <i></i>${tool('out','缩小',icon('M5 12h14'))}<button class="flat" data-fc="reset" id="flow-zoom">100%</button>${tool('in','放大',addMark)}${tool('fit','适应画布',centerMark)}</div>
              </div>
              <div id="flow-map" tabindex="0" aria-label="工作流画布，双击空白处添加节点，拖动空白处平移，滚轮缩放">
                <div id="flow-plane"><svg id="flow-wires" aria-label="工作流连线" width="1" height="1"></svg><div id="flow-nodes"></div></div>
                <div id="flow-empty" hidden>${ico('flow')}<strong>从一个 AI 节点开始</strong><span>双击空白处，或从团队选择一位成员。</span>
                  <button class="primary" data-fc="add">${addMark}添加节点</button></div>
                <div id="flow-count"></div>
              </div>
              <div class="fc-help" id="flow-help"></div>
            </section>
            <aside class="flow-sidebar">
              <section class="panel">
              ${head('play','运行工作流')}
              <div class="flow-fields">
                <label>话题或任务<textarea rows="3" maxlength="8000" id="flow-topic" placeholder="例如，为一期短视频设计开场…"></textarea></label>
                <div class="fc-pair">
                  <label>会话模式<select id="flow-mode"><option value="discussion">自由讨论</option><option value="task">任务</option></select></label>
                  <label>联网检索<select id="flow-source"><option value="auto">自动选择</option><option value="off">关闭</option><option value="moltbook">Moltbook</option><option value="github">GitHub</option><option value="web">网页</option></select></label>
                </div>
                <label class="check" id="flow-grant"><input id="flow-edit" type="checkbox">允许编辑独立工作树</label>
                <label class="check" id="flow-read-grant"><input id="flow-read" type="checkbox">本次允许 API 读取项目文本</label>
                <label class="fc-delay">定时总结<input type="number" min="0" max="1440" step="1" id="flow-delay" required>分钟后</label>
                <p class="flow-note" id="flow-rights"></p>
                <button class="primary" id="flow-run" data-fc="run" type="button"></button>
                <p class="error" id="flow-error" role="alert"></p>
              </div>
              </section>
              <section class="panel fc-recent">
                ${head('clock','最近运行','<button type="button" class="flat" data-page="room">会话记录</button>')}
                <div id="flow-results" aria-live="polite"></div>
              </section>
            </aside>
          </div></div>`;
        $('flow-topic').value=ask.topic;$('flow-delay').value=ask.delay;
        const v=$('flow-view');
        v.addEventListener('click',onClick);v.addEventListener('input',onInput);
        $('flow-list').onchange=e=>{const f=templates().find(f=>f.id===e.target.value);if(f&&discardable())load(f);else e.target.value=flow.id;};
        view().onpointerdown=down;view().onpointermove=move;
        view().onpointerup=end;view().onpointercancel=cancel;view().onlostpointercapture=()=>{if(drag)cancel()};
        view().ondblclick=e=>{if(!busy&&!e.target.closest('button,[data-node],select,input,.wire-hit'))picker(point(e));};
        view().addEventListener('wheel',e=>{
            if(e.ctrlKey||drag)return;
            e.preventDefault();const r=view().getBoundingClientRect();
            zoom(Math.exp(-Math.sign(e.deltaY)*.135),e.clientX-r.left,e.clientY-r.top);
        },{passive:false});
        observer?.disconnect();
        observer=new ResizeObserver(()=>{if(!drag)fit()});observer.observe(view());
        paint();fit();
    }
    function card(n){
        const m=getMember(n.member),name=esc(m?.name||'成员已失效'),id=esc(n.member);
        const idx=db.state.team.findIndex(v=>v.id===n.member);
        const badge=[ico('flow'),pencil,ico('compass'),ico('run'),ico('team')][Math.max(0,idx)%5];
        const description=esc(n.prompt||'点击设置节点指令…');
        return `<article tabindex="0" role="group" aria-label="${name} 节点" data-node="${id}" data-flow-id="${id}" style="left:${n.x}px;top:${n.y}px" class="flow-node tone-${idx%5}${n.enabled?'':' off'}${active===n.member?' selected':''}">
          <div class="fc-nodehead"><div class="fc-nodeicon">${badge}</div>
          <div class="fc-who"><strong>${name}</strong><small title="${esc(m?.position)}">${esc(m?.position||label[m?.engine])}</small></div>
          ${tool('drop','移除 '+name,ico('close'))}</div>
          <button data-fc="edit" class="fc-prompt" title="${description}"><span>${description}</span>${pencil}</button>
          <div class="fc-foot">
            <label><input type="checkbox" data-enabled aria-label="启用 ${name}" ${n.enabled?'checked':''}><span data-status-text>${n.enabled?'参与':'跳过'}</span></label>
            ${ask.mode==='discussion'?`<label>回答<select aria-label="${name}的回答次数" data-node-count>${[1,2,3,4].map(k=>`<option value="${k}" ${k===n.count?'selected':''}>${k} 次</option>`).join('')}</select></label>`:'<small>单次任务</small>'}
          </div>
          <button class="fc-port input" data-port="in" aria-label="${name} 的输入端" title="输入端 · 接收上游结果"></button>
          <button class="fc-port output" data-port="out" aria-label="${name} 的输出端" title="输出端 · 拖向下游成员"></button>
        </article>`;
    }
    function curve(a,b){
        const dx=Math.max(54,Math.abs(b.x-a.x)*.48);
        return `M${a.x} ${a.y} C${a.x+dx} ${a.y} ${b.x-dx} ${b.y} ${b.x} ${b.y}`;
    }
    const port=(n,side)=>({x:n.x+(side==='out'?W:0),y:n.y+H/2});
    function wires(){
        let html=`<defs><linearGradient id="fc-link" gradientUnits="objectBoundingBox"><stop stop-color="#508afa"/><stop offset="1" stop-color="#9872ef"/></linearGradient></defs>`;
        for(const [i,[from,to]] of flow.edges.entries()){
            const a=node(from),b=node(to);if(!a||!b)continue;
            const p=port(a,'out'),q=port(b,'in'),d=curve(p,q);
            const x=(p.x+q.x)/2,y=(p.y+q.y)/2;
            const title='断开 '+(getMember(from)?.name||'')+' 到 '+(getMember(to)?.name||'')+' 的连线';
            html+=`<g class="wire${a.enabled&&b.enabled?'':' muted'}" data-unlink="${i}">
                <path d="${d}" class="wire-line" stroke="${p.y===q.y||p.x===q.x?'#7182ed':'url(#fc-link)'}"/>
                <path d="${d}" class="wire-hit"><title>${esc(title)}</title></path>
                <g class="wire-cross" transform="translate(${x} ${y})"><circle r="11"/><path d="M-4 -4L4 4M-4 4L4 -4"/></g>
            </g>`;
        }
        if(drag?.kind==='wire'){
            const p=port(node(drag.id),drag.side);
            html+=`<path d="${drag.side==='out'?curve(p,drag.cursor):curve(drag.cursor,p)}" class="wire-draft"/>`;
        }
        $('flow-wires').innerHTML=html;
    }
    function paint(){
        if(!view())return;
        lastTeam=JSON.stringify(db.state.team);
        $('flow-nodes').innerHTML=flow.nodes.map(card).join('');
        $('flow-empty').hidden=!!flow.nodes.length;
        const options=templates().map(f=>[f.id,f.id===flow.id?flow.name:f.name]);
        if(!options.some(x=>x[0]===flow.id))options.push([flow.id,flow.name]);
        $('flow-list').innerHTML=options.map(([id,name])=>`<option value="${esc(id)}">${esc(name)}</option>`).join('');
        $('flow-list').value=flow.id;
        wires();controls();results();
    }
    function controls(){
        if(!view())return;
        const team=chosen(),p=rules(),task=ask.mode==='task';
        const count=task?team.length:flow.nodes.reduce((sum,n)=>sum+(n.enabled?n.count:0),0);
        $('flow-state').textContent=changed()||!flow.revision?'未保存':'已保存';
        $('flow-count').textContent=team.length+' / '+flow.nodes.length+' 个节点参与　·　'+flow.edges.length+' 条连线';
        $('flow-run').textContent=busy?'正在提交…':((changed()||!flow.revision?'保存并运行':'运行工作流')+' · '+count+(task?' 项':' 次回答'));
        $('flow-mode').value=ask.mode;
        $('flow-source').value=p.network===false?'off':ask.source;
        $('flow-grant').hidden=!canWrite();$('flow-edit').checked=canWrite()&&ask.edit;
        const read=task&&p.curlRead&&!$('flow-edit').checked&&team.some(m=>m.engine==='Api');
        $('flow-read-grant').hidden=!read;$('flow-read').checked=!!(read&&ask.read);
        $('flow-rights').textContent=(task?$('flow-edit').checked?(p.curlWrite?'已允许编辑独立工作树。':'API 成员没有写入权限。'):$('flow-read').checked?'本次 API 可读取项目文本。':'本次任务只读。':'上游答完后，下游接收结果。无依赖的节点可并行。')+
            (p.network===false?'系统已禁用联网检索。':'')+(db.state.mode==='ready'?'':'调度已暂停。')+' 定时填 0 自动识别。';
        for(const el of $('flow-view').querySelectorAll('button:not([data-job]),input,select,textarea'))el.disabled=busy;
        if(!busy){
            $('flow-save').disabled=!!flow.revision&&!changed();
            $('flow-run').disabled=team.length===0;
            $('flow-source').disabled=p.network===false;
            for(const [id,disable] of Object.entries({remove:!flow.revision,undo:!undo.length,redo:!redo.length,arrange:!flow.nodes.length})){
                $('flow-view').querySelector('[data-fc="'+id+'"]').disabled=disable;
            }
        }
        guide();
    }
    function guide(){
        if(!view())return;
        for(const el of view().querySelectorAll('[data-node]'))el.classList.toggle('connecting',el.dataset.node===pending?.id);
        $('flow-help').textContent=pending?'再点击另一个节点的'+(pending.side==='in'?'输出':'输入')+'端完成连接，按 Esc 取消。':'拖动节点排版，拖动空白处平移，滚轮缩放。右端拖到左端连线，点击连线可断开。';
    }
    function results(){
        const all=db.state.jobs.filter(j=>j.delivery?.canvas===flow.id);
        const latest=all.reduce((best,j)=>!best||j.id>best.id?j:best,null)?.delivery.round;
        const jobs=all.filter(j=>j.delivery.round===latest).sort((a,b)=>a.stage-b.stage||a.id-b.id);
        for(const n of flow.nodes){
            const el=row(n.member);if(!el)continue;
            const mine=jobs.filter(j=>j.member_id===n.member);
            const j=mine.find(x=>x.status==='running')||mine.find(x=>x.status==='queued')||mine.at(-1);
            const status=j&&n.enabled?jobStatus(j):'';
            const txt=status?(label[status]||status):n.enabled?'参与':'跳过';
            el.dataset.status=status;el.querySelector('[data-status-text]').textContent=txt;
        }
        const html=jobs.length?jobs.map(j=>`<button type="button" data-job="${j.id}" class="flow-job"><span><b>${esc(j.addressed_as)}</b> · #${j.id}${j.delivery.passes>1?' · '+j.delivery.pass+'/'+j.delivery.passes:''}</span><small class="statusword ${esc(j.status)}">${esc(label[jobStatus(j)]||j.status)}</small></button>`).join(''):'<p class="flow-note">运行后，点击任务查看输出和用量。</p>';
        if($('flow-results').innerHTML!==html)$('flow-results').innerHTML=html;
    }
    function select(id){
        active=id;
        for(const el of view().querySelectorAll('[data-node]'))el.classList.toggle('selected',el.dataset.node===id);
    }
    function connect(from,to){
        pending=null;guide();
        if(from===to)throw Error('不能连接节点自身');
        if(flow.edges.some(([a,b])=>a===from&&b===to))throw Error('两个节点已经相连');
        change(()=>flow.edges.push([from,to]));
    }
    function down(e){
        if(busy||drag||e.button!==0||!e.isPrimary)return;
        const el=e.target.closest('[data-node]'),id=el?.dataset.node,side=e.target.closest('[data-port]')?.dataset.port;
        if(!side&&e.target.closest('button,select,label,input,textarea,[data-unlink]'))return;
        if(!side){pending=null;guide();}
        select(id||'');
        const n=node(id);
        drag={ptr:e.pointerId,kind:side?'wire':id?'node':'pan',id,side,fromX:e.clientX,fromY:e.clientY,
            x:n?.x??camera.x,y:n?.y??camera.y,before:state(),cursor:point(e),moved:false};
        if(el)el.focus({preventScroll:true});else view().focus({preventScroll:true});
        view().setPointerCapture(e.pointerId);view().classList.add('moving');e.preventDefault();
    }
    function move(e){
        if(drag?.ptr!==e.pointerId)return;
        const dx=e.clientX-drag.fromX,dy=e.clientY-drag.fromY;
        if(!drag.moved&&Math.hypot(dx,dy)<3)return;
        drag.moved=true;
        if(drag.kind==='pan'){camera.x=drag.x+dx;camera.y=drag.y+dy;transform();return;}
        if(drag.kind==='wire'){
            drag.cursor=point(e);
            const over=document.elementFromPoint(e.clientX,e.clientY)?.closest('[data-node]')?.dataset.node;
            view().querySelectorAll('[data-node]').forEach(el=>el.classList.toggle('dropzone',el.dataset.node===over&&over!==drag.id));
        }else{
            const n=node(drag.id),el=row(drag.id);
            n.x=Math.round(drag.x+dx/camera.z);n.y=Math.round(drag.y+dy/camera.z);
            el.style.left=n.x+'px';el.style.top=n.y+'px';
        }
        wires();
    }
    function end(e){
        if(drag?.ptr!==e.pointerId)return;
        move(e);const d=drag;drag=null;view().classList.remove('moving');
        view().querySelectorAll('.dropzone').forEach(el=>el.classList.remove('dropzone'));
        if(d.kind==='node'){checkpoint(d.before);controls();return;}
        if(d.kind==='pan')return;
        wires();
        const over=document.elementFromPoint(e.clientX,e.clientY)?.closest('[data-node]')?.dataset.node;
        try{
            if(d.moved){
                pending=null;
                if(over)connect(...(d.side==='out'?[d.id,over]:[over,d.id]));
            }else linkClick(d.id,d.side);
        }catch(err){notify(err.message);}
        guide();
    }
    function linkClick(id,side){
        if(pending&&pending.side!==side)connect(...(side==='in'?[pending.id,id]:[id,pending.id]));
        else pending=pending?.id===id&&pending.side===side?null:{id,side};
        guide();
    }
    function cancel(){
        if(drag?.kind==='node')flow=JSON.parse(drag.before);
        drag=null;pending=null;
        if(view()){view().classList.remove('moving');paint();}
    }
    function discardable(){return !changed()||confirm('当前画布尚未保存。要放弃这次修改吗？');}
    function load(next){
        flow=structuredClone(next);baseline=state();active='';undo=[];redo=[];pending=null;
        if(flow.revision)remember();
        ask.read=false;ask.edit=permission==='worktree';
        $('flow-error').textContent='';paint();fit();
    }
    function picker(place){
        const free=orderedTeam(db.state.team).filter(m=>!node(m.id));
        modal('添加节点',`<div class="fc-picker">${free.map(m=>`<button type="button" class="outline" data-pick="${esc(m.id)}"><b>${esc(m.name)}</b><small>${esc(m.position)} · ${esc(label[m.engine])}</small>${addMark}</button>`).join('')||'<p class="copy">每个成员可放置一次。需要更多节点时，可以添加团队成员。</p>'}</div>
            <div class="modal-actions"><button class="outline" id="fc-create-member">${addMark}新建团队成员</button></div>`);
        $('dlgbody').querySelectorAll('[data-pick]').forEach(b=>b.onclick=()=>{dismiss();add(b.dataset.pick,place)});
        $('fc-create-member').onclick=()=>{editMember();$('member-form').dataset.toCanvas=flow.id;};
    }
    function add(id,place){
        if(!view()||node(id)||!getMember(id))return;
        const n=buildNode(id);
        if(place){
            n.x=Math.round(place.x-W/2);n.y=Math.round(place.y-H/2);
        }else if(flow.nodes.length){
            const last=flow.nodes.at(-1); n.x=last.x+DX;n.y=last.y;
            while(flow.nodes.some(v=>Math.abs(v.x-n.x)<W+18&&Math.abs(v.y-n.y)<H+18))n.y+=DY;
        }
        active=id;change(()=>flow.nodes.push(n),!place);
    }
    function removeNode(id){
        active='';change(()=>{flow.nodes=flow.nodes.filter(n=>n.member!==id);flow.edges=flow.edges.filter(e=>!e.includes(id));});
    }
    function editor(id){
        const n=node(id);
        const peers=flow.nodes.filter(p=>p!==n);
        modal('节点设置 · '+esc(getMember(id).name),`<form id="fc-edit" class="inputs"><label>节点指令（选填）<textarea maxlength="1000" rows="4" id="fc-prompt" placeholder="例如，根据其他成员的想法写一版口播稿">${esc(n.prompt)}</textarea></label>
            <div class="copy">只发给这个节点，运行时会附在共同话题之后。</div>
            ${peers.length?'<div class="fc-parent"><b>接收哪些节点的结果</b>'+peers.map(p=>`<label class="check"><input type="checkbox" name="parent" value="${esc(p.member)}" ${flow.edges.some(e=>e[0]===p.member&&e[1]===id)?'checked':''}>${esc(getMember(p.member)?.name)}</label>`).join('')+'</div>':''}
            <p class="error" id="dlg-error"></p><div class="modal-actions"><button type="button" class="outline" id="fc-edit-member">编辑成员</button><button class="primary">应用设置</button></div></form>`);
        $('fc-edit-member').onclick=()=>editMember(id);
        $('fc-edit').onsubmit=e=>{
            e.preventDefault();e.stopPropagation();
            const prompt=$('fc-prompt').value.trim();
            const sources=new FormData(e.target).getAll('parent');
            try{
                change(()=>{node(id).prompt=prompt;flow.edges=flow.edges.filter(e=>e[1]!==id).concat(sources.map(a=>[a,id]));});dismiss();
            }catch(e){$('dlg-error').textContent=e.message;}
        };
        $('fc-prompt').focus();
    }
    function nameDialog(act){
        const isNew=act==='new',copy=act==='copy';
        if(isNew&&!discardable())return;
        modal(isNew?'新建工作流':copy?'另存为新工作流':'重命名工作流',`<form class="inputs" id="fc-name-form">
             ${inputField('fc-name','工作流名称',isNew?'':flow.name+(copy?' 副本':''),'required maxlength="48" placeholder="例如，短视频脚本"')}
             ${isNew?optionField('fc-template','初始布局',{blank:'空白画布',team:'按团队顺序生成',merge:'并行讨论与汇总'},'blank'):''}
             <p class="error" id="dlg-error"></p>
             <div class="modal-actions"><button class="primary">${isNew?'创建画布':copy?'保存副本':'应用名称'}</button></div>
             </form>`);
        $('fc-name-form').onsubmit=async e=>{
            e.preventDefault();e.stopPropagation();
            const name=$('fc-name').value.trim();
            if(!name||templates().some(f=>f.name===name&&(act!=='rename'||f.id!==flow.id))){
                $('dlg-error').textContent=name?'工作流名称已存在':'请填写名称';return;
            }
            if(isNew)load(starter($('fc-template').value,name));
            else if(copy)load({...flow,id:crypto.randomUUID(),revision:0,name});
            else change(()=>flow.name=name);
            dismiss();
            if(copy||isNew)try{await submit(false)}catch(err){error(err.message)}
        };
        $('fc-name').select();
    }
    const retries=new Map();
    async function post(route,body){
        const key=JSON.stringify(body);
        if(retries.get(route)?.key!==key)retries.set(route,{key,id:crypto.randomUUID()});
        const requestId=retries.get(route).id;
        await request('room/'+route,{requestId,...body});
        retries.delete(route);
    }
    function error(message){if($('flow-error'))$('flow-error').textContent=message;notify(message);}
    async function submit(run){
        if(run&&!ask.topic.trim()){$('flow-topic').focus();throw Error('请输入本次话题或任务');}
        if(run&&!$('flow-delay').reportValidity())return;
        if(run&&!chosen().length)throw Error('请先添加并启用节点');
        const message={text:ask.topic.trim(),target:'*',mode:ask.mode,source:rules().network===false?'off':ask.source,
            edit:$('flow-edit').checked,readFiles:$('flow-read').checked,delayMinutes:Number(ask.delay)};
        busy=true;controls();
        try{
            if(changed()||!flow.revision){
                await post('canvas',{canvas:flow});
                flow.revision++;baseline=state();remember();undo=[];redo=[];
            }
            if(run){
                await post('message',{...message,canvasId:flow.id,canvasRevision:flow.revision});
                ask.topic='';ask.edit=permission==='worktree';ask.read=false;ask.delay='0';
                if($('flow-topic')){$('flow-topic').value='';$('flow-delay').value='0';}
            }
            notify(run?'工作流已提交':'画布已保存');
        }finally{await refresh(true);busy=false;if(view())paint();}
    }
    function onInput(e){
        const el=e.target,id=el.closest('[data-node]')?.dataset.node;
        if(el.hasAttribute('data-enabled'))return change(()=>node(id).enabled=el.checked);
        if(el.hasAttribute('data-node-count'))return change(()=>node(id).count=Number(el.value));
        switch(el.id){
            case 'flow-topic':ask.topic=el.value;return;
            case 'flow-delay':ask.delay=el.value;return;
            case 'flow-source':ask.source=el.value;break;
            case 'flow-mode':ask.read=false;ask.mode=el.value;ask.edit=permission==='worktree';paint();return;
            case 'flow-edit':ask.read=false;ask.edit=el.checked;break;
            case 'flow-read':ask.read=el.checked;break;
            default:return;
        }
        controls();
    }
    async function onClick(e){
        if(busy||drag)return;
        const id=e.target.closest('[data-node]')?.dataset.node;
        const edge=e.target.closest('[data-unlink]')?.dataset.unlink;
        const portSide=e.target.closest('[data-port]')?.dataset.port;
        const act=e.target.closest('[data-fc]')?.dataset.fc;
        $('flow-error').textContent='';
        try{
            if(edge!=null)return change(()=>flow.edges.splice(Number(edge),1));
            if(portSide&&e.detail===0)return linkClick(id,portSide);
            if(!act)return;
            switch(act){
                case 'new':case 'rename':case 'copy':return nameDialog(act);
                case 'in':return zoom(1.18);
                case 'out':return zoom(1/1.18);
                case 'reset':return zoom(1/camera.z);
                case 'fit':return fit();
                case 'undo':case 'redo':return restore(act==='undo');
                case 'arrange':return change(()=>arrange(),true);
                case 'add':return picker();
                case 'drop':return removeNode(id);
                case 'edit':return editor(id);
                case 'remove':
                    if(!confirm('删除「'+flow.name+'」及其画布？已提交的任务和会话记录会保留。'))return;
                    busy=true;controls();
                    try{await post('remove-canvas',{canvasId:flow.id,canvasRevision:flow.revision});await refresh(true);init();}
                    finally{busy=false;if(view()){paint();fit();}}return;
                case 'save':case 'run':return await submit(act==='run');
            }
        }catch(err){error(err.message);}
    }
    document.addEventListener('keydown',e=>{
        if(!view()||busy||$('dialog').open||e.target.closest('input,textarea,select,[contenteditable]'))return;
        if(e.key==='Escape'){cancel();select('');return;}
        if(drag)return;
        if((e.ctrlKey||e.metaKey)&&['z','y'].includes(e.key.toLowerCase())){
            e.preventDefault();restore(e.key.toLowerCase()==='z'&&!e.shiftKey);return;
        }
        if(!active||!node(active)||!view().contains(document.activeElement))return;
        if(e.key==='Delete'){e.preventDefault();return removeNode(active);}
        if(e.target.hasAttribute('data-node')&&e.key==='Enter')return editor(active);
        const dir={ArrowRight:[1,0],ArrowLeft:[-1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[e.key];
        if(dir){e.preventDefault();const d=e.shiftKey?40:8;change(()=>{node(active).x+=dir[0]*d;node(active).y+=dir[1]*d;});row(active).focus({preventScroll:true});}
    });
    window.addEventListener('beforeunload',e=>{if(flow&&changed()){e.preventDefault();e.returnValue=true;}});
    function render(){
        const p=rules();
        if(!p.curlRead)ask.read=false;
        ask.mode??=p.mode==='task'?'task':'discussion';
        if(permission!==p.permission){permission=p.permission;ask.edit=permission==='worktree';}
        if(!flow)init();
        if(!view()){drag=null;pending=null;mount();return;}
        if(drag)return;
        if(!busy&&!changed()&&flow.revision){
            const saved=templates().find(f=>f.id===flow.id);
            if(!saved){init();paint();fit();return;}
            if(saved.revision!==flow.revision){load(saved);return;}
        }
        if(lastTeam!==JSON.stringify(db.state.team))paint();
        else{controls();results();}
    }
    render.memberAdded=(id,canvasId)=>{if(flow?.id===canvasId)add(id);};
    return render;
})();
