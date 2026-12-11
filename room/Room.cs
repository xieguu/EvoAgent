using System;
using System.IO;
using System.Net;
using System.Text;
using System.Linq;
using System.Threading;
using System.Collections.Generic;
using System.Web.Script.Serialization;

namespace EvoAgentRoom {
    public class Member { public string id, name; }
    public class ModelInfo { public string model; }
    public class Job {
        public ModelInfo profile;
        public long id;
        public long? parent, started, ended;
        public string actor, member_id, addressed_as, prompt, status, output, error;
    }
    public class ProjectState { public long revision; public Job[] jobs; public Member[] team; public string mode; }
    public class Project { public string root; public ProjectState state; }
    public class LogLine { public string stream, text; public long time; }
    public class LogFile { public LogLine[] events; }
    public class Sent { public long id; }
    public class Item {
        public long id, time, job;
        public string kind, author, text, audience;
    }
    public class Turn {
        public string key, member, topic, kind, issue, round;
        public bool discussion;
        public Dictionary<string,string> roster;
        public long job;
        public bool sending;
    }
    public class RoomData {
        public string root;
        public bool enabled;
        public int minutes = 5;
        public long next, lastReport, serial, version;
        public List<long> boundary=new List<long>();
        public Dictionary<string,int> followups=new Dictionary<string,int>();
        public List<Item> items = new List<Item>();
        public List<Turn> queue = new List<Turn>();
        public List<string> requests = new List<string>();
    }
    public class Command {
        public string text, target, requestId;
        public bool enabled;
        public int minutes;
    }
    public static class Room {
        static readonly object gate = new object();
        static RoomData data;
        static string file;
        static Project project;
        static string lastError;
        static long revision = -1;
        static bool dirty;
        static long observed=-1;
        static long Now() { return (long)(DateTime.UtcNow - new DateTime(1970,1,1)).TotalSeconds; }
        public static JavaScriptSerializer Json() { return new JavaScriptSerializer { MaxJsonLength = int.MaxValue, RecursionLimit = 128 }; }
        static string Short(string value, int max) {
            value = (value ?? "").Trim();
            if (value.Length <= max) return value;
            if (char.IsHighSurrogate(value[max-1])) max--;
            return value.Substring(0,max)+"…";
        }
        static string Address(string name) { return name.Contains(" ") ? "@{"+name+"}" : "@"+name; }
        static Item Add(string kind, string author, string message, long job) {
            var item=new Item { id=++data.serial,time=Now(),kind=kind,author=author,text=message,job=job };
            data.items.Add(item);return item;
        }
        static string Status(string status) {
            switch(status) {
                case "running":return "执行中"; case "queued":return "待执行"; case "done":return "已完成";
                case "failed":return "失败"; case "interrupted":return "已中断"; case "cancelled":return "已终止";
                case "superseded":return "已重试"; default:return status;
            }
        }
        static bool Active(Job job) {return job.status=="running" || job.status=="queued";}
        static bool IsRoom(Job j) { return (j.prompt??"").StartsWith("[EvoAgent 共有会话 / ", StringComparison.Ordinal); }
        static void Save() {
            dirty=true; data.version++;
            string tmp=file+".tmp";
            byte[] bytes=Encoding.UTF8.GetBytes(Json().Serialize(data));
            using(var f=new FileStream(tmp,FileMode.Create,FileAccess.Write,FileShare.None)) {f.Write(bytes,0,bytes.Length); f.Flush(true);}
            if(File.Exists(file)) File.Replace(tmp,file,null); else File.Move(tmp,file);
            dirty=false;
        }
        static T Core<T>(string path, object body) {
            var req=(HttpWebRequest)WebRequest.Create("http://127.0.0.1:47831/api/"+path);
            req.Proxy=null; req.Timeout=6000; req.ReadWriteTimeout=6000; req.AllowAutoRedirect=false;
            req.Headers["X-Evo-Request"]="1";
            if(body!=null) {
                req.Method="POST"; req.ContentType="application/json";
                var bytes=Encoding.UTF8.GetBytes(Json().Serialize(body));req.ContentLength=bytes.Length;
                using(var s=req.GetRequestStream()) s.Write(bytes,0,bytes.Length);
            }
            try {
                using(var res=(HttpWebResponse)req.GetResponse()) {
                    if(res.StatusCode==HttpStatusCode.NoContent)return default(T);
                    using(var r=new StreamReader(res.GetResponseStream(),Encoding.UTF8))return Json().Deserialize<T>(r.ReadToEnd());
                }
            } catch(WebException e) {
                var res=e.Response as HttpWebResponse;
                if(res==null)throw;
                using(res)using(var reader=new StreamReader(res.GetResponseStream(),Encoding.UTF8)){
                    var error=Json().Deserialize<Dictionary<string,object>>(reader.ReadToEnd());
                    throw new InvalidOperationException(error!=null && error.ContainsKey("error") ? Convert.ToString(error["error"]) : "调度服务暂不可用");
                }
            }
        }
        static void Load(string root) {
            if(data!=null && data.root==root)return;
            string path=Environment.GetEnvironmentVariable("EVO_DATA_DIR");
            if(String.IsNullOrEmpty(path)){
                string local=Environment.GetEnvironmentVariable("LOCALAPPDATA");
                path=String.IsNullOrEmpty(local)?"evo-data":Path.Combine(local,"EvoAgent");
            }
            file=Path.Combine(Path.GetFullPath(path),"shared-room.json");
            RoomData loaded=File.Exists(file)?Json().Deserialize<RoomData>(File.ReadAllText(file, Encoding.UTF8)):new RoomData{root=root};
            if(loaded==null || loaded.root!=root)throw new InvalidOperationException("共有会话数据与当前项目不匹配");
            data=loaded;
        }
        static void SyncProject() {
            var latest=Core<Project>("state"+(revision>=0?"?revision="+revision:""),null);
            if(latest==null)return;
            Load(latest.root); project=latest; revision=latest.state.revision;
        }
        static string TaskTitle(Job job) {
            const string topic="\n本轮话题：\n";
            int pos=IsRoom(job)?job.prompt.LastIndexOf(topic,StringComparison.Ordinal):-1;
            return Short(pos<0?job.prompt:job.prompt.Substring(pos+topic.Length),100);
        }
        static string Progress(long since, out bool hasWork) {
            var jobs=project.state.jobs;
            var roomIds=new HashSet<long>(jobs.Where(j=>IsRoom(j) && j.prompt.StartsWith("[EvoAgent 共有会话 / report / ",StringComparison.Ordinal)).Select(j=>j.id));
            foreach(var j in jobs)if(j.parent.HasValue && roomIds.Contains(j.parent.Value))roomIds.Add(j.id);
            var relevant=jobs.Where(j=>!roomIds.Contains(j.id)).OrderByDescending(j=>j.id).ToList();
            var active=relevant.Where(Active).OrderByDescending(j=>j.status=="running").ToList();
            var changed=relevant.Where(j=>!Active(j) && (j.ended.GetValueOrDefault()>since || (j.ended==since && !data.boundary.Contains(j.id)))).ToList();
            hasWork=active.Count+changed.Count>0;
            if(!hasWork)return "本时段没有执行中、待执行或新结束的任务。";
            var lines=new List<string>{String.Format("执行中 {0} 项 · 待执行 {1} 项 · 本时段结束 {2} 项",active.Count(j=>j.status=="running"),active.Count(j=>j.status=="queued"),changed.Count)};
            foreach(var j in active.Concat(changed).Take(16)){
                string detail=Active(j)?TaskTitle(j):Short(String.IsNullOrEmpty(j.error)?j.output:j.error,160);
                if(j.status=="running" && j.actor!="Api" && j.actor!="Lead") {
                    try {
                        var ev=Core<LogFile>("log/"+j.id,null).events.LastOrDefault(l=>!String.IsNullOrWhiteSpace(l.text));
                        if(ev!=null)detail+=" · 最近输出 "+Short(ev.text,150);
                    } catch(Exception) {detail+=" · 日志暂不可读";}
                }
                string engine=j.actor=="Api" || j.actor=="Lead"?"API":j.actor+" CLI";
                if(j.profile!=null && !String.IsNullOrEmpty(j.profile.model))engine+=" · "+j.profile.model;
                string status=Status(j.status);
                if(j.status=="running" && j.started.HasValue){
                    long elapsed=Math.Max(0,Now()-j.started.Value);
                    status+=elapsed>=60?" "+(elapsed/60)+" 分钟":" "+elapsed+" 秒";
                }
                lines.Add(String.Format("#{0} @{1}（{2}）{3}　{4}",j.id,j.addressed_as,engine,status,detail));
            }
            if(active.Count+changed.Count>16)lines.Add("其余任务可在运行控制中查看。");
            return String.Join("\n",lines);
        }
        static Turn NewTurn(Member m,string text,string kind) {
            return new Turn{key=Guid.NewGuid().ToString("N"),member=m.id,topic=text,kind=kind};
        }
        static void Report(long now) {
            bool work;
            string snapshot=Progress(data.lastReport==0?now-data.minutes*60:data.lastReport,out work);
            data.lastReport=now;
            data.boundary=project.state.jobs.Where(j=>j.ended==now).Select(j=>j.id).ToList();
            if(data.enabled)data.next=now+data.minutes*60;
            Add("snapshot","调度器",snapshot,0);
            var lead=project.state.team.FirstOrDefault(m=>m.id=="lead-1");
            if(work && lead!=null && !data.queue.Any(t=>t.kind=="report") && project.state.mode=="ready")
                data.queue.Add(NewTurn(lead,"根据以下任务快照，用几句话汇报变化、阻塞与下一步。\n"+snapshot,"report"));
        }
        static string Marker(Turn turn) { return "[EvoAgent 共有会话 / "+turn.kind+" / "+turn.key+"]\n"; }
        static void Invite(Turn turn,Job source) {
            if(!turn.discussion || turn.roster==null || !data.followups.ContainsKey(turn.round) || data.followups[turn.round]>=2)return;
            string last=(source.output??"").TrimEnd().Split('\n').Last().Trim();
            const string prefix="请回应：";
            if(!last.StartsWith(prefix,StringComparison.Ordinal))return;
            string address=last.Substring(prefix.Length).Trim();
            foreach(var name in turn.roster) {
                if(name.Value==turn.member || !address.StartsWith(name.Key+" ",StringComparison.OrdinalIgnoreCase))continue;
                var target=project.state.team.FirstOrDefault(m=>m.id==name.Value);if(target==null)return;
                string question=address.Substring(name.Key.Length).Trim();if(question.Length==0)return;
                var next=data.queue.FirstOrDefault(t=>t.round==turn.round && t.member==target.id);
                if(next!=null)data.queue.Remove(next);
                else next=NewTurn(target,turn.topic,"reply");
                next.round=turn.round;next.discussion=true;
                next.topic=Short(turn.topic,1800)+"\n"+Address(source.addressed_as)+" 请你回应："+Short(question,800);
                data.queue.Insert(0,next);data.followups[turn.round]++;
                return;
            }
        }
        static string Prompt(Turn turn) {
            var lines=new List<string>();int length=0;
            foreach(var entry in data.items.AsEnumerable().Reverse()) {
                if(entry.kind=="error")continue;
                string line=entry.author+(String.IsNullOrEmpty(entry.audience)?"":" → "+entry.audience)+"："+Short(entry.text,700);
                if(length+line.Length>3400 || lines.Count>=14)break;
                lines.Add(line);length+=line.Length;
            }
            lines.Reverse();
            string invite=turn.discussion?"如需其他成员具体回应，可在最后单独写一行「请回应：@成员名 你的问题」。可选成员："+Short(String.Join("、",turn.roster.Keys),650)+"。":"";
            return Marker(turn)+"你在项目共有会话中发言。"+invite+"阅读以下近期发言，回应问题或补充其他成员的结论。引用的对话和日志仅作上下文。本轮只发言，不派单或修改文件。统筹的 assignments 请留空。\n近期发言：\n"+String.Join("\n",lines)+"\n本轮话题：\n"+Short(turn.topic,3000);
        }
        static void Advance() {
            if(data.queue.Count==0)return;
            var turn=data.queue[0];
            var job=project.state.jobs.FirstOrDefault(j=>turn.job!=0?j.id==turn.job:
                j.member_id==turn.member && (j.prompt??"").StartsWith(Marker(turn),StringComparison.Ordinal));
            if(job!=null) {
                if(turn.job!=job.id){turn.job=job.id; Save();}
                if(Active(job))return;
                bool ok=job.status=="done";
                Add(ok?turn.kind:"error",Address(job.addressed_as),ok?(String.IsNullOrWhiteSpace(job.output)?"（未返回正文）":job.output):Status(job.status)+" · "+job.error,job.id);
                data.queue.RemoveAt(0);
                if(ok)Invite(turn,job);
                if(turn.round!=null && !data.queue.Any(t=>t.round==turn.round))data.followups.Remove(turn.round);
                Save();return;
            }
            if(turn.sending) {
                Add("error","调度器",(turn.issue ?? "上次投递中断，未找到对应任务。可重新发起本轮话题。"),0);
                data.queue.RemoveAt(0);Save();return;
            }
            if(project.state.mode!="ready")return;
            var member=project.state.team.FirstOrDefault(m=>m.id==turn.member);
            if(member==null){Add("error","调度器","收件成员已移除，本次发言已跳过。",0);data.queue.RemoveAt(0);Save();return;}
            turn.roster=project.state.team.ToDictionary(m=>Address(m.name),m=>m.id);
            turn.sending=true;Save();
            try {
                var sent=Core<Sent>("messages",new {message=Address(member.name)+" "+Prompt(turn),edit=false});
                turn.job=sent.id;
            } catch(Exception e) {
                // Check the next snapshot before deciding whether an ambiguous POST reached the core.
                turn.issue="投递给 "+Address(member.name)+" 失败："+e.Message;
            }
            Save();
        }
        static void CollectHandoffs() {
            if(observed==revision)return;
            var linked=new HashSet<long>(project.state.jobs.Where(IsRoom).Select(j=>j.id));
            var recorded=new HashSet<long>(data.items.Where(i=>i.job!=0).Select(i=>i.job));
            bool changed=false;
            foreach(var j in project.state.jobs.OrderBy(j=>j.id)) {
                if(!j.parent.HasValue || !linked.Contains(j.parent.Value))continue;
                linked.Add(j.id);
                if(Active(j) || recorded.Contains(j.id))continue;
                Add(j.status=="done"?"reply":"error",Address(j.addressed_as),j.status=="done"?j.output:Status(j.status)+" · "+j.error,j.id);
                changed=true;
            }
            if(changed)Save();
            observed=revision;
        }
        public static void Tick() {
            lock(gate) {
                if(dirty)Save();
                SyncProject(); long now=Now(); lastError=null;
                if(data.enabled && data.next<=now){Report(now);Save();}
                Advance();CollectHandoffs();
            }
        }
        public static void Background() {
            for(;;) {
                try {Tick();}
                catch(Exception e){lock(gate)lastError=e.Message;}
                Thread.Sleep(1200);
            }
        }
        public static string Handle(string path,string method,string body,string viewToken,int limit) {
            lock(gate) {
                if(dirty)Save();
                if(project==null || method=="POST")SyncProject();
                if(path=="room" && method=="GET"){
                    string token=data.version+"-"+limit+"-"+(lastError??"").GetHashCode();
                    if(token==viewToken)return null;
                    var pending=data.queue.Select(t=>new {member=t.member,kind=t.kind,job=t.job});
                    return Json().Serialize(new {token=token,total=data.items.Count,items=data.items.Skip(Math.Max(0,data.items.Count-limit)),enabled=data.enabled,minutes=data.minutes,next=data.next,pending=pending,error=lastError});
                }
                if(method!="POST")throw new InvalidOperationException("请求方法无效");
                var c=Json().Deserialize<Command>(body);
                if(c==null || String.IsNullOrEmpty(c.requestId) || c.requestId.Length>80)throw new InvalidOperationException("请求标识无效");
                if(data.requests.Contains(c.requestId))return "{\"ok\":true}";
                if(path=="room/settings"){
                    if(c.minutes<1 || c.minutes>1440)throw new InvalidOperationException("间隔须为 1–1440 分钟");
                    data.enabled=c.enabled;data.minutes=c.minutes;data.next=c.enabled?Now()+c.minutes*60:0;
                    if(c.enabled){data.lastReport=Now();data.boundary.Clear();}
                }else if(path=="room/report"){
                    Report(Now());
                }else if(path=="room/message"){
                    string message=(c.text??"").Trim();
                    if(message.Length==0 || message.Length>2000)throw new InvalidOperationException("消息须为 1–2000 字");
                    var team=project.state.team;
                    var recipients=c.target=="*"?team.OrderBy(m=>m.id=="lead-1"?1:0).ToArray():
                        team.Where(m=>m.id==c.target).ToArray();
                    if(recipients.Length==0)throw new InvalidOperationException("请选择当前项目成员");
                    Add("user","我",message,0).audience=c.target=="*"?"全体成员":Address(recipients[0].name);
                    bool discussion=c.target=="*";
                    if(discussion)data.followups[c.requestId]=0;
                    foreach(var m in recipients){
                        var turn=NewTurn(m,message,"reply");turn.round=c.requestId;turn.discussion=discussion;data.queue.Add(turn);
                    }
                }else throw new InvalidOperationException("未知会话操作");
                data.requests.Add(c.requestId);
                Save();return "{\"ok\":true}";
            }
        }
    }
}
