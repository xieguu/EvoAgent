use crate::{model::{Actor,Config,Profile},wire::{self,Wire}};
use anyhow::{Context,Result};
use serde_json::{Value,json};
use std::{env,fs,path::{Path,PathBuf}};

pub(crate) const BASE:&str="https://dsh.xiemaike.cc.cd/cpa/v1";
const MODEL:&str="gpt-6-luna";
#[derive(Clone)]
pub struct Defaults {
    file:PathBuf, status:String, model:String, provider:String, effort:String,
    provider_base:String, protocol:Wire, key_env:String, provider_key:Option<String>, accepts_api_key_file:bool,
    pub projects:Vec<String>,
}
impl Defaults {
    pub(crate) fn empty(file:PathBuf)->Self {
        Self {file,status:"未找到配置，使用预设".into(),model:String::new(),provider:String::new(),effort:String::new(),provider_base:String::new(),protocol:Wire::Chat,key_env:String::new(),provider_key:None,accepts_api_key_file:false,projects:Vec::new()}
    }
    pub fn load()->Self {
        let home=env::var_os("CODEX_HOME").filter(|s|!s.is_empty()).map(PathBuf::from)
            .or_else(||env::var_os(if cfg!(windows){"USERPROFILE"}else{"HOME"}).map(|s|PathBuf::from(s).join(".codex")));
        let mut d=Self::empty(home.unwrap_or_default().join("config.toml"));
        if let Err(e)=d.read(){if d.file.exists(){d.status=format!("本机配置读取失败（{}），使用预设",if e.downcast_ref::<std::io::Error>().is_some(){"文件不可读"}else{"TOML 格式有误"});}}
        d
    }
    fn read(&mut self)->Result<()> {
        let text=fs::read_to_string(&self.file)?;
        let doc=crate::codex_config::parse(text.trim_start_matches('\u{feff}')).context("TOML 格式有误")?;
        let profile=doc.get("profile").and_then(|v|v.as_str()).and_then(|k|doc.get("profiles")?.get(k));
        let field=|n:&str|profile.and_then(|p|p.get(n)).or_else(||doc.get(n)).and_then(|v|v.as_str()).unwrap_or("").trim().to_owned();
        self.model=field("model");self.provider=field("model_provider");self.effort=field("model_reasoning_effort");
        let p=doc.get("model_providers").and_then(|m|m.get(&self.provider));
        let val=|k:&str|p.and_then(|p|p.get(k)).and_then(|v|v.as_str()).unwrap_or("").trim().to_owned();
        let mut url=val("base_url");
        if url.is_empty() && (self.provider.is_empty() || self.provider=="openai"){url=field("openai_base_url");}
        if !url.is_empty() && wire::split(&url).is_ok(){
            self.provider_base=url;
            self.protocol=match val("wire_api").to_ascii_lowercase().as_str(){"chat"|"chat_completions"=>Wire::Chat,"anthropic"|"ath"|"messages"=>Wire::Anthropic,_=>Wire::Responses};
            self.key_env=val("env_key");self.provider_key=Some(val("experimental_bearer_token")).filter(|s|!s.is_empty());
            self.accepts_api_key_file=p.and_then(|p|p.get("requires_openai_auth")).and_then(|v|v.as_bool())==Some(true);
        }
        if let Some(projects)=doc.get("projects").and_then(|p|p.as_object()){
            self.projects=projects.iter().filter(|(path,v)|v.get("trust_level").and_then(|v|v.as_str())==Some("trusted") && Path::new(path).is_absolute() && Path::new(path).is_dir()).map(|(path,_)|path.clone()).take(32).collect();
        }
        self.status="已读取本机 Codex 配置".into();Ok(())
    }
    fn api_base<'a>(&'a self,cfg:&'a Config)->&'a str {
        if !cfg.api_endpoint.trim().is_empty(){&cfg.api_endpoint}else if !self.provider_base.is_empty(){&self.provider_base}else{BASE}
    }
    pub fn effective(&self,cfg:&Config,actor:Actor,raw:&Profile)->Profile {
        let mut p=raw.clone();
        if actor==Actor::Codex {
            if p.entry.is_empty(){p.entry=if cfg.codex_path.is_empty(){"codex".into()}else{cfg.codex_path.clone()};}
            if p.model.is_empty(){p.model=self.model.clone();}
            if p.provider.is_empty(){p.provider=self.provider.clone();}
            if p.effort.is_empty(){p.effort=self.effort.clone();}
        } else if actor==Actor::Api {
            if p.endpoint.is_empty(){p.endpoint=self.api_base(cfg).into();}
            let local=wire::same_service(&p.endpoint,&self.provider_base);
            if p.model.is_empty(){
                p.model=if !cfg.api_model.trim().is_empty(){cfg.api_model.clone()}else if !self.provider_base.is_empty() && !self.model.is_empty(){self.model.clone()}else{MODEL.into()};
            }
            if p.protocol.is_none(){p.protocol=wire::split(&p.endpoint).ok().and_then(|(_,w)|w).or(Some(if local{self.protocol}else{Wire::Chat}));}
        }
        p
    }
    pub fn key(&self,cfg:&Config,base:&str)->Option<String>{
        let read_env=|name:&str|if !name.is_empty() && !name.eq_ignore_ascii_case("MOLTBOOK_API_KEY"){env::var(name).ok().filter(|v|!v.is_empty())}else{None};
        if wire::same_service(base,&self.provider_base){
            if let Some(k)=read_env(&self.key_env).or_else(||self.provider_key.clone()){return Some(k);}
            if self.accepts_api_key_file {
                let path=self.file.with_file_name("auth.json");
                if let Some(doc)=fs::read_to_string(path).ok().and_then(|s|serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok()){
                    if doc["auth_mode"].as_str().is_none_or(|m|m.eq_ignore_ascii_case("apikey")) {
                        if let Some(k)=doc["OPENAI_API_KEY"].as_str().filter(|k|!k.is_empty()){return Some(k.to_owned());}
                    }
                }
            }
        }
        if wire::same_service(base,if cfg.api_endpoint.is_empty(){BASE}else{&cfg.api_endpoint}){return read_env(&cfg.api_key_env);}
        None
    }
    pub fn public(&self,cfg:&Config)->Value {
        json!({"source":self.file,"status":self.status,"codex":self.effective(cfg,Actor::Codex,&Profile::default()),
            "api":self.effective(cfg,Actor::Api,&Profile::default()),"projects":self.projects})
    }
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn active_provider_and_profile_only()->Result<()>{
        let tmp=tempfile::tempdir()?;let file=tmp.path().join("config.toml");
        fs::write(&file,"profile='desk'\nmodel='root'\n[profiles.desk]\nmodel='custom'\nmodel_provider='p'\nmodel_reasoning_effort='high'\n[model_providers.p]\nbase_url='https://one.invalid/p/v1'\nwire_api='responses'\nexperimental_bearer_token='fixture'\n")?;
        let mut d=Defaults::empty(file);d.read()?;
        let cfg:Config=serde_json::from_str(include_str!("../config.example.json"))?;
        let a=d.effective(&cfg,Actor::Api,&Profile::default());assert_eq!(a.model,"custom");assert_eq!(a.protocol,Some(Wire::Responses));
        assert_eq!(d.key(&cfg,&a.endpoint).as_deref(),Some("fixture"));assert!(d.key(&cfg,"https://two.invalid/v1").is_none());
        assert!(!d.public(&cfg).to_string().contains("fixture"));Ok(())
    }
}
