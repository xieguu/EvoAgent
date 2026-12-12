// Only the page renderer is global. Form controls survive state polling.
const renderFlow=(()=>{
    const stages=new Map(), skipped=new Set(), retries=new Map();
    const draft={topic:'',delay:'0',source:'auto',mode:null,edit:false,read:false,passes:1};
    let permission=null, busy=false, round='', boardKey='', resultsKey='';
    const rules=()=>db.settings.policy||{};
    const stage=m=>Number(stages.get(m.id)??m.stage??1);
    const ordered=()=>[...db.state.team].sort((a,b)=>stage(a)-stage(b));
    const selected=()=>ordered().filter(m=>!skipped.has(m.id));
    const allowEdit=()=>draft.mode==='task'&&['worktree','ask'].includes(rules().permission)
        &&selected().some(m=>rules().curlWrite||!['Api','Lead'].includes(m.engine));
    const valid=n=>Number.isInteger(n)&&n>=1&&n<=999;

    function mount(){
        $('main').innerHTML=pageHead('工作流','按数字从小到大调用成员。同号成员并行，全部结束后进入下一阶段。')+
        `<div id="flow-view">
          <section class="panel flow-board">
            ${head('team','调用顺序','<div class="actions"><button type="button" class="flat" id="flow-reset">撤销修改</button><button type="button" class="outline" id="flow-save">保存顺序</button></div>')}
            <div class="flow-tools"><span id="flow-count"></span><button class="flat" type="button" id="flow-select"></button></div>
            <div id="flow-map"></div>
            <p class="flow-note">勾选本次参与的成员。输入 1–999 设置阶段，或用上下箭头移到相邻阶段。保存顺序会更新团队配置。</p>
          </section>
          <aside class="flow-sidebar">
            <section class="panel">
              ${head('run','运行工作流')}
              <div class="flow-fields">
                <label>话题或任务<textarea rows="4" maxlength="8000" id="flow-topic" placeholder="例如，比较两个方案并给出建议…"></textarea></label>
                <div class="flow-choices">
                  <label>会话模式<select id="flow-mode"><option value="discussion">讨论</option><option value="task">任务</option></select></label>
                  <label>联网检索<select id="flow-source"><option value="auto">自动选择</option><option value="off">关闭</option><option value="moltbook">Moltbook</option><option value="github">GitHub</option><option value="web">网页</option></select></label>
                </div>
                <label class="check" id="flow-grant"><input id="flow-edit" type="checkbox">允许编辑独立工作树</label>
                <label class="check" id="flow-read-grant"><input id="flow-read" type="checkbox">本次允许 API 读取项目文本</label>
                <label class="flow-delay" id="flow-passes-box">讨论轮数<select id="flow-passes"><option>1</option><option>2</option><option>3</option><option>4</option></select>轮</label>
                <p class="flow-note" id="flow-rights"></p>
                <label class="flow-delay">总结时间<input type="number" min="0" max="1440" step="1" id="flow-delay" required>分钟后</label>
                <p class="flow-note">填 0 自动识别话题中的时间，最多 1440 分钟。</p>
                <button class="primary" id="flow-run" type="button"></button>
                <p class="error" id="flow-error" role="alert"></p>
              </div>
            </section>
            <section class="panel">
              ${head('clock','最近批次','<button type="button" class="flat" data-page="room">会话记录</button>')}
              <div id="flow-results" aria-live="polite"></div>
            </section>
          </aside>
        </div>`;
        boardKey=resultsKey='';
        $('flow-topic').value=draft.topic;
        $('flow-delay').value=draft.delay;
        $('flow-view').addEventListener('click',onClick);
        $('flow-view').addEventListener('input',onInput);
        // Let a pointer click on another node finish before rearranging the map.
        let pressing=false;
        $('flow-map').addEventListener('pointerdown',()=>{
            pressing=true;
            const release=()=>{
                pressing=false;
                window.removeEventListener('pointerup',release);
                window.removeEventListener('pointercancel',release);
            };
            window.addEventListener('pointerup',release);
            window.addEventListener('pointercancel',release);
        });
        $('flow-view').addEventListener('change',e=>{
            if(!pressing&&e.target.hasAttribute('data-flow-stage')&&e.target.validity.valid)drawBoard();
        });
        $('flow-view').addEventListener('keydown',e=>{
            if(e.key==='Enter'&&e.target.hasAttribute('data-flow-stage')&&e.target.reportValidity())drawBoard();
        });
    }
    function node(m){
        const id=esc(m.id),name=esc(m.name),n=stage(m),off=skipped.has(m.id);
        const move=(direction,title,icon,disabled)=>`<button type="button" data-flow-move="${direction}" title="${title}" aria-label="${name}，${title}" ${disabled?'disabled':''}>${icon}</button>`;
        return `<div class="flow-node${off?' flow-skip':''}" data-flow-id="${id}">
          <label class="flow-who">
            <input type="checkbox" data-flow-pick ${off?'':'checked'}>
            <span><strong>${name}</strong><small>${esc(label[m.engine]||m.engine)}</small></span>
          </label>
          <div class="flow-order">
            ${move(-1,'移到上一阶段','↑',n<=1)}
            <input type="number" min="1" max="999" step="1" required aria-label="${name}的阶段" data-flow-stage value="${esc(stages.get(m.id)??n)}">
            ${move(1,'移到下一阶段','↓',n>=999)}
          </div>
        </div>`;
    }
    function drawBoard(){
        const groups=new Map();
        for(const m of ordered()){
            const n=stage(m);
            if(!groups.has(n))groups.set(n,[]);
            groups.get(n).push(m);
        }
        const key=JSON.stringify(Array.from(groups,([n,team])=>[n,team.map(m=>[m.id,m.name,m.engine,skipped.has(m.id)])]));
        if(boardKey===key)return;
        const map=$('flow-map'),active=document.activeElement;
        const member=active?.closest('[data-flow-id]')?.dataset.flowId;
        const index=member?Array.from(active.closest('[data-flow-id]').querySelectorAll('button,input')).indexOf(active):-1;
        const rows=Array.from(groups,([n,team])=>{
            const count=team.filter(m=>!skipped.has(m.id)).length;
            return `<div class="flow-stage ${count?'':'flow-muted'}">
              <div class="flow-stop"><b>${valid(n)?String(n).padStart(2,'0'):'?'}</b><small>${count>1?count+' 人并行':count?'单人':'跳过'}</small></div>
              <div class="flow-branches">${team.map(m=>node(m)).join('')}</div>
            </div>`;
        }).join('');
        map.innerHTML=rows||'<p class="empty">请先在系统设置中添加成员。</p>';
        boardKey=key;
        if(index>=0){
            const row=Array.from(map.querySelectorAll('[data-flow-id]')).find(el=>el.dataset.flowId===member);
            row?.querySelectorAll('button,input')[index]?.focus({preventScroll:true});
        }
    }
    function controls(){
        const team=selected(), count=team.length, p=rules(), dirty=stages.size>0;
        const cap=db.settings.daily_reported_usd_limit?1:db.settings.max_parallel_tasks;
        $('flow-count').textContent=`已选 ${count} / ${db.state.team.length} 人 · ${new Set(team.map(stage)).size} 个阶段`+(cap?' · 并发上限 '+cap:'');
        $('flow-select').textContent=count&&count===db.state.team.length?'清空选择':'全选';
        $('flow-save').disabled=$('flow-reset').disabled=busy||!dirty;
        $('flow-run').disabled=busy||!count;
        $('flow-run').textContent=busy?'正在提交…':(dirty?'保存顺序并运行':'运行工作流')+' · '+count+' 人';
        $('flow-mode').value=draft.mode;
        $('flow-source').value=p.network===false?'off':draft.source;
        $('flow-source').disabled=busy||p.network===false;
        $('flow-grant').hidden=!allowEdit();
        $('flow-edit').checked=allowEdit()&&draft.edit;
        const readAllowed=draft.mode==='task'&&p.curlRead&&!$('flow-edit').checked&&team.some(m=>m.engine==='Api');
        $('flow-read-grant').hidden=!readAllowed;
        $('flow-read').checked=!!(readAllowed&&draft.read);
        $('flow-passes-box').hidden=draft.mode!=='discussion';
        $('flow-passes').value=String(draft.passes);
        $('flow-rights').textContent=(draft.mode==='discussion'?'自由讨论，每位成员每轮发言一次。':allowEdit()&&draft.edit?
            (p.curlWrite?'本次允许编辑独立工作树。':'本次允许编辑，API 成员无写入权限。'):$('flow-read').checked?'本次 API 可读取项目文本。':'本次任务只读。')+
            (p.network===false?'系统已禁用联网检索。':'')+(db.state.mode==='ready'?'':'调度器未启动，任务可能需要等待。');
        for(const el of $('flow-view').querySelectorAll('#flow-map input,#flow-select,#flow-edit,#flow-mode,#flow-delay,#flow-read,#flow-passes'))el.disabled=busy;
    }
    function results(){
        const jobs=db.state.jobs.filter(j=>j.delivery?.round);
        const latest=round||jobs.reduce((top,j)=>!top||j.id>top.id?j:top,null)?.delivery.round;
        const list=jobs.filter(j=>j.delivery.round===latest).sort((a,b)=>a.delivery.pass-b.delivery.pass||a.stage-b.stage||a.id-b.id);
        for(const row of $('flow-map').querySelectorAll('[data-flow-id]')){
            const mine=list.filter(j=>j.member_id===row.dataset.flowId);
            const j=mine.find(x=>x.status==='running')||mine.find(x=>x.status==='queued')||mine.at(-1);
            let mark=row.querySelector('.flow-progress');
            if(!j||skipped.has(j.member_id)||stage(getMember(j.member_id))!==j.stage){
                mark?.remove();delete row.dataset.status;continue;
            }
            if(!mark){
                mark=document.createElement('small');
                mark.className='flow-progress';
                row.querySelector('.flow-who span').append(mark);
            }
            const status=jobStatus(j);
            row.dataset.status=status;
            const text='#'+j.id+' · '+(j.delivery.passes>1?'第 '+j.delivery.pass+' 轮 · ':'')+(label[status]||status);
            if(mark.textContent!==text)mark.textContent=text;
        }
        const html=latest?`<div class="flow-results-head"><b>批次 ${esc(String(latest).slice(0,8))}</b><span>${list.filter(j=>j.status==='running').length} 人运行中</span></div>`+
            (list.map(j=>`<button class="flow-job" type="button" data-job="${Number(j.id)}">
              <span><strong>${esc(j.addressed_as||getMember(j.member_id)?.name||j.member_id)}</strong><small>${j.delivery.passes>1?'第 '+j.delivery.pass+' 轮 · ':''}阶段 ${esc(j.stage??'—')} · #${Number(j.id)}</small></span>
              <span class="statusword ${esc(j.status)}">${esc(label[jobStatus(j)]||j.status)}</span>
            </button>`).join('')||'<p class="flow-note">已提交，等待派单…</p>'):'<p class="flow-note">运行后可在这里查看成员状态和任务详情。</p>';
        if(resultsKey!==html){
            const focused=document.activeElement?.closest('#flow-results [data-job]')?.dataset.job;
            $('flow-results').innerHTML=html;
            resultsKey=html;
            if(focused)Array.from($('flow-results').querySelectorAll('[data-job]')).find(el=>el.dataset.job===focused)?.focus({preventScroll:true});
        }
    }
    function assign(id,value){
        const m=getMember(id);
        if(!m)return;
        if(Number(value)===(m.stage??1))stages.delete(id);
        else stages.set(id,value);
    }
    function onInput(e){
        const el=e.target,id=el.closest('[data-flow-id]')?.dataset.flowId;
        switch(el.id){
            case 'flow-topic':draft.topic=el.value;return;
            case 'flow-delay':draft.delay=el.value;return;
            case 'flow-source':draft.source=el.value;return;
            case 'flow-passes':draft.passes=Number(el.value);return;
            case 'flow-read':draft.read=el.checked;break;
            case 'flow-mode':draft.read=false;draft.mode=el.value;draft.edit=permission==='worktree';break;
            case 'flow-edit':draft.read=false;draft.edit=el.checked;break;
            default:
                if(el.hasAttribute('data-flow-stage'))assign(id,el.value);
                else if(el.hasAttribute('data-flow-pick')){
                    draft.read=false;
                    if(el.checked)skipped.delete(id);else skipped.add(id);
                    drawBoard();
                }else return;
        }
        controls();
    }
    async function post(route,body){
        const key=JSON.stringify(body);
        if(retries.get(route)?.key!==key)retries.set(route,{key,id:crypto.randomUUID()});
        const requestId=retries.get(route).id;
        await request(route,{requestId,...body});
        retries.delete(route);
        return requestId;
    }
    async function submit(run){
        const topic=draft.topic,text=topic.trim(),members=selected().map(m=>m.id);
        for(const input of $('flow-map').querySelectorAll('[data-flow-stage]'))if(!input.reportValidity())return;
        if(!db.state.team.every(m=>valid(stage(m))))throw Error('阶段必须是 1 到 999 之间的整数');
        if(run){
            if(!members.length)throw Error('请先勾选参与成员');
            if(!text){$('flow-topic').focus();throw Error('请输入话题或任务');}
            if(!$('flow-delay').reportValidity())return;
        }
        const message={text,target:'*',members,mode:draft.mode,schedule:'staged',edit:allowEdit()&&draft.edit,
            readFiles:$('flow-read').checked,passes:draft.mode==='discussion'?draft.passes:1,
            source:rules().network===false?'off':draft.source,delayMinutes:Number(draft.delay)};
        busy=true;controls();
        let saved=false;
        try{
            if(stages.size){
                await post('room/order',{stages:db.state.team.map(m=>({id:m.id,stage:stage(m)}))});
                saved=true;
            }
            if(run){
                round=await post('room/message',message);
                if(draft.topic===topic){draft.topic='';if($('flow-topic'))$('flow-topic').value='';}
                draft.edit=permission==='worktree';draft.read=false;draft.passes=1;if(draft.source!=='off')draft.source='auto';draft.delay='0';if($('flow-delay'))$('flow-delay').value=0;
            }
            notify(run?'工作流已提交':'团队顺序已保存');
        }catch(error){
            if(saved)throw Error('顺序已保存，提交工作流失败。'+error.message);
            throw error;
        }finally{
            try{await refresh(true);}
            finally{
                busy=false;
                if($('flow-view'))render();
            }
        }
    }
    async function onClick(e){
        const b=e.target.closest('button');
        if(!b||busy||b.dataset.job||b.dataset.page)return;
        $('flow-error').textContent='';
        try{
            if(b.id==='flow-save'||b.id==='flow-run')return await submit(b.id==='flow-run');
            if(b.id==='flow-reset'){stages.clear();boardKey='';}
            else if(b.id==='flow-select'){
                draft.read=false;if(skipped.size)skipped.clear();else db.state.team.forEach(m=>skipped.add(m.id));
            }else if(b.dataset.flowMove){
                const m=getMember(b.closest('[data-flow-id]').dataset.flowId),n=stage(m),dir=Number(b.dataset.flowMove);
                const levels=ordered().map(stage).filter(valid);
                const next=dir<0?levels.findLast(x=>x<n):levels.find(x=>x>n);
                assign(m.id,Math.min(999,Math.max(1,next??n+dir)));
            }else return;
            drawBoard();controls();results();
        }catch(error){
            if($('flow-error'))$('flow-error').textContent=error.message;
            notify(error.message);
        }
    }
    function render(){
        const p=rules();
        if(!p.curlRead)draft.read=false;
        draft.mode??=p.mode==='task'?'task':'discussion';
        if(permission!==p.permission){permission=p.permission;draft.edit=permission==='worktree';}
        for(const id of stages.keys()){
            const m=getMember(id);
            if(!m||stage(m)===m.stage)stages.delete(id);
        }
        for(const id of skipped)if(!getMember(id))skipped.delete(id);
        if(!$('flow-view'))mount();
        if(!document.activeElement?.hasAttribute('data-flow-stage'))drawBoard();
        controls();results();
    }
    return render;
})();
