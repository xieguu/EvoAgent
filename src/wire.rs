use crate::model::validate_endpoint;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Wire {
    #[serde(rename="chat", alias="chat/completions")] Chat,
    #[serde(rename="responses", alias="response")] Responses,
    #[serde(rename="anthropic", alias="ath", alias="messages")] Anthropic,
}
impl Wire {
    pub fn suffix(self) -> &'static str {
        match self { Self::Chat => "/chat/completions", Self::Responses => "/responses", Self::Anthropic => "/messages" }
    }
    pub fn payload(self, model:&str, messages:&Value)->Result<Value> {
        let rows=messages.as_array().context("缺少消息数组")?;
        if self==Self::Chat {return Ok(json!({"model":model,"messages":rows,"stream":false}));}
        let mut system=Vec::new();
        let mut turns=Vec::new();
        for m in rows {
            let content=m["content"].as_str().context("内部消息缺少文本")?;
            match m["role"].as_str() {
                Some("system"|"developer")=>system.push(content),
                Some("user"|"assistant")=>turns.push(m.clone()),
                _=>anyhow::bail!("不支持的消息角色"),
            }
        }
        let mut body=match self {
            Self::Responses=>json!({"model":model,"input":turns,"stream":false}),
            Self::Anthropic=>json!({"model":model,"messages":turns,"max_tokens":4096,"stream":false}),
            Self::Chat=>unreachable!(),
        };
        if !system.is_empty(){body[if self==Self::Responses {"instructions"} else {"system"}]=json!(system.join("\n\n"));}
        Ok(body)
    }
    pub fn text(self, data:&Value)->Result<String>{
        let collect=|blocks:&Value, kind:&str|->String {
            blocks.as_array().into_iter().flatten().filter(|v|v["type"]==kind)
                .filter_map(|v|v["text"].as_str()).collect::<Vec<_>>().join("\n")
        };
        let reply=match self {
            Self::Chat=>{let c=&data["choices"][0]["message"]["content"];c.as_str().map(str::to_owned).unwrap_or_else(||collect(c,"text"))}
            Self::Responses=>{
                ensure!(!matches!(data["status"].as_str(),Some("failed"|"cancelled"|"incomplete")),"Responses 状态：{}",data["status"]);
                let t=data["output"].as_array().into_iter().flatten().filter(|v|v["type"]=="message")
                    .map(|m|collect(&m["content"],"output_text")).filter(|s|!s.is_empty()).collect::<Vec<_>>().join("\n");
                if t.is_empty(){data["output_text"].as_str().unwrap_or("").to_owned()}else{t}
            }
            Self::Anthropic=>collect(&data["content"],"text"),
        };
        ensure!(!reply.trim().is_empty(),"{:?} 响应中没有可显示的文本，请核对协议与模型",self);
        Ok(reply)
    }
}

// A versioned prefix is kept verbatim. A bare origin gets the conventional /v1.
pub fn split(raw:&str)->Result<(String, Option<Wire>)>{
    let raw=raw.trim();
    ensure!(!raw.chars().any(|c|c.is_control() || c=='\\'),"API 地址含无效字符");
    validate_endpoint(raw)?;
    let url=reqwest::Url::parse(raw)?;
    let mut base=url.as_str().trim_end_matches('/').to_owned();
    let mut detected=None;
    for wire in [Wire::Chat,Wire::Responses,Wire::Anthropic] {
        if url.path().trim_end_matches('/').ends_with(wire.suffix()) {
            base.truncate(base.len()-wire.suffix().len()); detected=Some(wire);break;
        }
    }
    if reqwest::Url::parse(&base)?.path().trim_matches('/').is_empty() && detected.is_none(){base.push_str("/v1");}
    Ok((base,detected))
}
pub fn endpoint(raw:&str,wire:Wire)->Result<String>{Ok(format!("{}{}",split(raw)?.0,wire.suffix()))}
pub fn same_service(a:&str,b:&str)->bool {matches!((split(a),split(b)),(Ok((a,_)),Ok((b,_))) if a==b)}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn replaces_old_suffix_and_preserves_gateway_prefix(){
        for raw in ["https://example.org/cpa/v1/","https://example.org/cpa/v1/chat/completions/","https://example.org/cpa/v1/messages"]{
            assert_eq!(endpoint(raw,Wire::Responses).unwrap(),"https://example.org/cpa/v1/responses");
        }
        assert_eq!(endpoint("https://example.org",Wire::Chat).unwrap(),"https://example.org/v1/chat/completions");
        assert!(!same_service("https://example.org/a/v1","https://example.org/b/v1"));
        assert!(split("https://example.org?key=1").is_err());
    }
}
