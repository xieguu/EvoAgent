//! A small, read-only decoder for the string and boolean values used by
//! Codex defaults. Other scalar types and arrays are consumed but not exposed.
use anyhow::{ensure, bail, Context, Result};
use serde_json::{json, Value};

struct Reader<'a>(&'a str);
impl Reader<'_> {
    fn eat(&mut self, token: &str) -> bool {
        if let Some(rest) = self.0.strip_prefix(token) {
            self.0 = rest;
            return true;
        }
        false
    }
    fn byte(&self) -> Option<u8> { self.0.bytes().next() }
    fn take(&mut self) -> Result<char> {
        let c = self.0.chars().next().context("unexpected end of input")?;
        self.0 = &self.0[c.len_utf8()..];
        Ok(c)
    }
    fn spaces(&mut self) { self.0 = self.0.trim_start_matches([' ', '\t']); }
    fn lines(&mut self) {
        loop {
            self.spaces();
            if self.eat("#") { self.0 = self.0.split_once('\n').map_or("", |x| x.1); }
            else if !self.eat("\n") { break; }
        }
    }
    fn quoted(&mut self, multi: bool) -> Result<String> {
        let mark = self.take()?;
        let pair = if mark == '"' { "\"\"" } else { "''" };
        let long = multi && self.eat(pair);
        if long { self.eat("\n"); }
        let mut result = String::new();
        loop {
            let c = self.take()?;
            if c == mark && (!long || self.eat(pair)) {
                if long {
                    for _ in 0..2 {
                        if self.byte() == Some(mark as u8) { result.push(self.take()?); }
                    }
                }
                break;
            }
            ensure!(long || c != '\n', "unexpected newline");
            if c != '\\' || mark == '\'' { result.push(c); continue; }
            if long {
                self.spaces();
                if self.eat("\n") { self.0 = self.0.trim_start_matches([' ', '\n', '\t']); continue; }
            }
            let e = self.take()?;
            result.push(match e {
                'b' => '\x08', 'f' => '\x0c', 'n' => '\n', 'r' => '\r', 't' => '\t',
                '"' | '\\' => e,
                'u' | 'U' => {
                    let mut code = 0;
                    for _ in 0..if e=='u' {4} else {8} {
                        code = code * 16 + self.take()?.to_digit(16).context("invalid unicode")?;
                    }
                    char::from_u32(code).context("invalid scalar")?
                }
                _ => bail!("unsupported escape")
            });
        }
        Ok(result)
    }
    fn key(&mut self) -> Result<Vec<String>> {
        let mut parts = vec![];
        loop {
            self.spaces();
            ensure!(parts.len()<64,"key too long");
            if matches!(self.byte(), Some(b'"' | b'\'')) {
                parts.push(self.quoted(false)?);
            } else {
                let n = self.0.bytes().take_while(|c| c.is_ascii_alphanumeric() || matches!(c,b'_' | b'-')).count();
                ensure!(n>0,"expected key");
                parts.push(self.0[..n].to_owned());
                self.0 = &self.0[n..];
            }
            self.spaces();
            if !self.eat(".") { break; }
        }
        Ok(parts)
    }
    fn value(&mut self, depth: usize) -> Result<Value> {
        ensure!(depth<=48,"too many nested values");
        self.spaces();
        if matches!(self.byte(),Some(b'"' | b'\'')) { return Ok(Value::String(self.quoted(true)?)); }
        if self.eat("[") {
            self.lines();
            while !self.eat("]") {
                self.value(depth+1)?;
                self.lines();
                if !self.eat(",") { ensure!(self.eat("]"),"unclosed list"); break; }
                self.lines();
            }
            return Ok(Value::Null);
        }
        if self.eat("{") {
            let mut v = json!({});
            self.spaces();
            while !self.eat("}") {
                let names = self.key()?;
                ensure!(self.eat("="),"expected assignment");
                insert(&mut v,&names,self.value(depth+1)?)?;
                self.spaces();
                if !self.eat(",") { ensure!(self.eat("}"),"unclosed inline table"); break; }
                self.spaces();
            }
            return Ok(v);
        }
        let n = self.0.find(['\n','#',',',']','}']).unwrap_or(self.0.len());
        let raw = self.0[..n].trim();
        self.0 = &self.0[n..];
        Ok(match raw {
            "true" => Value::Bool(true), "false" => Value::Bool(false),
            _ => {
                ensure!(!raw.is_empty() && raw.bytes().all(|c| c.is_ascii_alphanumeric() || b".: +-_".contains(&c)), "invalid value");
                Value::Null
            }
        })
    }
}
fn insert(mut at: &mut Value, names: &[String], v: Value) -> Result<()> {
    let (last, path) = names.split_last().context("empty key")?;
    for key in path {
        at = at.as_object_mut().context("invalid table")?.entry(key).or_insert_with(|| json!({}));
    }
    ensure!(at.as_object_mut().context("not a table")?.insert(last.clone(),v).is_none(),"duplicate key");
    Ok(())
}
pub fn parse(text: &str) -> Result<Value> {
    let content = text.replace("\r\n","\n");
    let mut r = Reader(&content);
    let mut doc = json!({});
    let mut prefix = vec![];
    let mut array_table = false;
    r.lines();
    while !r.0.is_empty() {
        if r.eat("[") {
            array_table = r.eat("[");
            prefix = r.key()?;
            ensure!(r.eat(if array_table {"]]" }else{"]"}),"invalid table");
        } else {
            let mut path = prefix.clone();
            path.extend(r.key()?);
            ensure!(r.eat("="),"missing equals");
            let v = r.value(0)?;
            if !array_table { insert(&mut doc,&path,v)?; }
        }
        r.spaces();
        ensure!(matches!(r.byte(),None | Some(b'\n' | b'#')),"unexpected suffix");
        r.lines();
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn quoted_paths_profiles_and_unrelated_arrays() -> Result<()> {
        let v = parse(r##"
# comments and dotted fields
model_providers.'a.b' = {wire_api="responses", requires_openai_auth=true}
misc=[1, # comment
"quoted # text", { other=[2,3] },]
prompt = """unrelated
model = "no" """
[projects.'C:\Users\中文\test']
trust_level="trusted" # comment
[profiles."d.e"]
model="a\u002eb#"
[[plugins]]
name='plugin'
[[plugins]]
name='other'
"##)?;
        assert_eq!(v["projects"][r"C:\Users\中文\test"]["trust_level"], "trusted");
        assert_eq!(v["profiles"]["d.e"]["model"],"a.b#");
        assert_eq!(v["model_providers"]["a.b"]["requires_openai_auth"],true);
        assert!(v.get("model").is_none());
        for bad in ["a = 'unterminated","a=1\na='b'","[broken","a={b=[1}","x='bad'garbage"] {
            assert!(parse(bad).is_err());
        }
        Ok(())
    }
}
