using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Diagnostics;
using System.Globalization;
using System.Threading;
using System.Collections.Generic;
using System.Web;

// A loopback front end for the existing 0.6 service. TcpListener runs under a
// standard Windows account without reserving an HTTP.sys URL prefix.
namespace EvoAgentRoom {
    public static class Host {
        const string RoomAddress="127.0.0.1:47832";
        const string CoreOrigin="http://127.0.0.1:47831";
        static readonly Encoding Utf8=new UTF8Encoding(false,true);
        static readonly Semaphore slots=new Semaphore(24,24);
        static string ReadHeader(Stream stream) {
            using(var buf=new MemoryStream()){
                int tail=0;
                while(buf.Length<16384){
                    int b=stream.ReadByte();
                    if(b<0)throw new EndOfStreamException();
                    buf.WriteByte((byte)b); tail=(tail<<8)|b;
                    if(tail==0x0d0a0d0a)return Encoding.ASCII.GetString(buf.ToArray());
                }
                throw new InvalidDataException("请求头过长");
            }
        }
        static byte[] ReadBody(Stream stream,int size){
            var body=new byte[size];int pos=0;
            while(pos<size){int n=stream.Read(body,pos,size-pos);if(n==0)throw new EndOfStreamException();pos+=n;}
            return body;
        }
        static void Reply(Stream s,int status,string type,byte[] body) {
            var header=Encoding.ASCII.GetBytes("HTTP/1.1 "+status+" "+((HttpStatusCode)status).ToString()+"\r\nContent-Type: "+type+
                "\r\nContent-Length: "+body.Length+"\r\nCache-Control: no-store\r\nConnection: close\r\nX-Frame-Options: DENY\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n\r\n");
            s.Write(header,0,header.Length); if(body.Length>0)s.Write(body,0,body.Length);
        }
        static void Error(Stream s,int status,string message) {
            Reply(s,status,"application/json; charset=utf-8",Utf8.GetBytes(Room.Json().Serialize(new {error=message})));
        }
        static void Proxy(Stream stream,string method,string target,byte[] body,bool api) {
            // Build from a fixed origin and a validated local path; never forward client headers.
            var req=(HttpWebRequest)WebRequest.Create(CoreOrigin+target);
            req.Method=method;req.Proxy=null;req.AllowAutoRedirect=false;req.Timeout=120000;req.ReadWriteTimeout=120000;
            if(api)req.Headers["X-Evo-Request"]="1";
            if(method=="POST"){
                req.ContentType="application/json";req.ContentLength=body.Length;
                using(var output=req.GetRequestStream())output.Write(body,0,body.Length);
            }
            HttpWebResponse upstream;
            try{upstream=(HttpWebResponse)req.GetResponse();}
            catch(WebException e){upstream=e.Response as HttpWebResponse;if(upstream==null){Error(stream,503,"项目调度服务暂不可用");return;}}
            using(upstream)using(var input=upstream.GetResponseStream())using(var output=new MemoryStream()){
                input.CopyTo(output);Reply(stream,(int)upstream.StatusCode,upstream.ContentType ?? "application/octet-stream",output.ToArray());
            }
        }
        static void Serve(TcpClient client) {
            using(client){
                var stream=client.GetStream();client.ReceiveTimeout=7000;client.SendTimeout=15000;
                try {
                    // A buffered reader avoids one socket read per header byte. Replies go directly to the socket.
                    var reader=new BufferedStream(stream,8192);
                    string[] lines=ReadHeader(reader).Split(new[]{"\r\n"},StringSplitOptions.RemoveEmptyEntries);
                    string[] first=lines[0].Split(' ');
                    if(first.Length!=3 || (first[0]!="GET" && first[0]!="POST")){Error(stream,405,"请求方法无效");return;}
                    string target=first[1],path=target.Split('?')[0];
                    if(!System.Text.RegularExpressions.Regex.IsMatch(target,@"^/(?:[a-zA-Z0-9./_-]*)(?:\?[^\s#]*)?$") || path.Contains("..") || path.Contains("//")){
                        Error(stream,400,"无效路径");return;
                    }
                    var headers=new Dictionary<string,string>(StringComparer.OrdinalIgnoreCase);
                    for(int n=1;n<lines.Length;n++){
                        int sep=lines[n].IndexOf(':');if(sep<1)throw new InvalidDataException("无效的请求头");
                        headers.Add(lines[n].Substring(0,sep),lines[n].Substring(sep+1).Trim());
                    }
                    string host,origin,marked;
                    bool api=path.StartsWith("/api/",StringComparison.Ordinal);
                    if(!headers.TryGetValue("Host",out host) || host!=RoomAddress ||
                        (headers.TryGetValue("Origin",out origin) && origin!="http://"+RoomAddress) ||
                        (api && (!headers.TryGetValue("X-Evo-Request",out marked) || marked!="1"))){
                        Error(stream,403,"仅允许本机控制台请求");return;
                    }
                    string length;int size=0;
                    if(headers.ContainsKey("Transfer-Encoding") || (headers.TryGetValue("Content-Length",out length) &&
                        (!Int32.TryParse(length,NumberStyles.None,CultureInfo.InvariantCulture,out size) || size>65536))){
                        Error(stream,413,"请求正文过大或格式无效");return;
                    }
                    byte[] body=ReadBody(reader,size);
                    if(path=="/api/room" || path.StartsWith("/api/room/",StringComparison.Ordinal)){
                        var query=HttpUtility.ParseQueryString(new Uri("http://"+RoomAddress+target).Query);
                        int limit;if(!Int32.TryParse(query["limit"],out limit) || limit<1)limit=60;
                        string result=Room.Handle(path.Substring(5),first[0],Utf8.GetString(body),query["revision"],limit);
                        if(result==null){Reply(stream,204,"application/json",new byte[0]);return;}
                        Reply(stream,200,"application/json; charset=utf-8",Utf8.GetBytes(result));return;
                    }
                    Proxy(stream,first[0],target,body,api);
                }
                catch(EndOfStreamException){}
                catch(IOException){}
                catch(Exception e){try{Error(stream,400,e.Message);}catch(IOException){}}
            }
        }
        static void Accept(TcpListener listener,Process core) {
            while(!core.HasExited) {
                if(!listener.Pending()){Thread.Sleep(45);continue;}
                var c=listener.AcceptTcpClient();
                if(!slots.WaitOne(0)){c.Close();continue;}
                ThreadPool.QueueUserWorkItem(delegate {try{Serve(c);}catch(SocketException){}catch(IOException){}finally{slots.Release();}});
            }
        }
        public static int Run(string exe) {
            ServicePointManager.DefaultConnectionLimit=32;
            ServicePointManager.Expect100Continue=false;
            var listener=new TcpListener(IPAddress.Loopback,47832);
            listener.ExclusiveAddressUse=true;
            listener.Start();
            try {
                var start=new ProcessStartInfo(Path.GetFullPath(exe),"--launch"){UseShellExecute=false};
                bool open=!String.IsNullOrEmpty(Environment.GetEnvironmentVariable("EVO_START_BROWSER"));
                start.EnvironmentVariables.Remove("EVO_START_BROWSER");
                using(var core=Process.Start(start)){
                    try {
                        // Only start the room after the child has bound its port. A second copy exits on bind failure.
                        for(int i=0;i<200 && !core.HasExited;i++){
                            if(i>0){try{using(var test=new TcpClient()){test.Connect(IPAddress.Loopback,47831);}break;}catch(SocketException){}}
                            Thread.Sleep(75);
                        }
                        if(core.WaitForExit(180))return core.ExitCode;
                        new Thread(Room.Background){IsBackground=true}.Start();
                        Console.WriteLine("EvoAgent  http://"+RoomAddress+"/");
                        if(open){try{Process.Start(Path.Combine(Environment.GetEnvironmentVariable("SystemRoot"),"explorer.exe"),"http://"+RoomAddress+"/");}catch(Exception e){Console.Error.WriteLine(e.Message);}}
                        Accept(listener,core);return core.ExitCode;
                    } finally {if(!core.HasExited){core.Kill();core.WaitForExit();}}
                }
            } finally {listener.Stop();}
        }
    }
}
