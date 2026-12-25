#[derive(Debug, Clone)]
pub enum VdfValue {
    Str(String),
    Obj(VdfObject),
}

#[derive(Debug, Clone, Default)]
pub struct VdfObject {
    pub entries: Vec<(String, VdfValue)>,
}

impl VdfObject {
    pub fn get_ci(&self, key: &str) -> Option<&VdfValue> {
        self.entries
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    pub fn get_str_ci(&self, key: &str) -> Option<&str> {
        match self.get_ci(key) {
            Some(VdfValue::Str(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn get_obj_ci(&self, key: &str) -> Option<&VdfObject> {
        match self.get_ci(key) {
            Some(VdfValue::Obj(o)) => Some(o),
            _ => None,
        }
    }

    pub fn get_obj_ci_mut(&mut self, key: &str) -> Option<&mut VdfObject> {
        self.entries
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .and_then(|(_, v)| match v {
                VdfValue::Obj(o) => Some(o),
                _ => None,
            })
    }

    pub fn set_str_ci(&mut self, key: &str, val: String) {
        if let Some((_, existing)) = self
            .entries
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
        {
            *existing = VdfValue::Str(val);
        } else {
            self.entries.push((key.to_string(), VdfValue::Str(val)));
        }
    }
}

struct Parser<'a> {
    chars: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        let bytes = input.as_bytes();
        // Strip UTF-8 BOM if present
        let start = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            3
        } else {
            0
        };
        Self {
            chars: bytes,
            pos: start,
        }
    }

    fn skip_ws_and_comments(&mut self) {
        while self.pos < self.chars.len() {
            let b = self.chars[self.pos];
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if b == b'/' && self.pos + 1 < self.chars.len() && self.chars[self.pos + 1] == b'/' {
                self.pos += 2;
                while self.pos < self.chars.len() && self.chars[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws_and_comments();
        self.chars.get(self.pos).copied()
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.skip_ws_and_comments();
        if self.pos >= self.chars.len() {
            return Err("VDF 意外结束".to_string());
        }
        if self.chars[self.pos] == b'"' {
            self.pos += 1;
            let mut out = Vec::new();
            while self.pos < self.chars.len() {
                let b = self.chars[self.pos];
                self.pos += 1;
                if b == b'"' {
                    return String::from_utf8(out)
                        .map_err(|_| "VDF 字符串 UTF-8 解码失败".to_string());
                } else if b == b'\\' && self.pos < self.chars.len() {
                    let esc = self.chars[self.pos];
                    self.pos += 1;
                    match esc {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        other => {
                            out.push(b'\\');
                            out.push(other);
                        }
                    }
                } else {
                    out.push(b);
                }
            }
            Err("VDF 字符串缺少闭合引号".to_string())
        } else {
            // Unquoted token
            let start = self.pos;
            while self.pos < self.chars.len() {
                let b = self.chars[self.pos];
                if b.is_ascii_whitespace() || b == b'{' || b == b'}' || b == b'"' {
                    break;
                }
                self.pos += 1;
            }
            if self.pos == start {
                return Err(format!("VDF 语法错误，位置 {}", self.pos));
            }
            Ok(String::from_utf8_lossy(&self.chars[start..self.pos]).to_string())
        }
    }

    fn parse_object_body(&mut self, expect_close_brace: bool) -> Result<VdfObject, String> {
        let mut obj = VdfObject::default();
        loop {
            match self.peek() {
                None => {
                    if expect_close_brace {
                        return Err("VDF 缺少闭合花括号 '}'".to_string());
                    }
                    break;
                }
                Some(b'}') => {
                    if expect_close_brace {
                        self.pos += 1;
                    }
                    break;
                }
                Some(_) => {
                    let key = self.parse_string()?;
                    match self.peek() {
                        Some(b'{') => {
                            self.pos += 1;
                            let child = self.parse_object_body(true)?;
                            obj.entries.push((key, VdfValue::Obj(child)));
                        }
                        Some(_) => {
                            let val = self.parse_string()?;
                            obj.entries.push((key, VdfValue::Str(val)));
                        }
                        None => return Err(format!("VDF 键 '{key}' 缺少值")),
                    }
                }
            }
        }
        Ok(obj)
    }
}

pub fn parse_vdf(input: &str) -> Result<VdfObject, String> {
    let mut parser = Parser::new(input);
    parser.parse_object_body(false)
}

fn escape_vdf_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn write_object(obj: &VdfObject, indent: usize, out: &mut String) {
    let pad = "\t".repeat(indent);
    for (k, v) in &obj.entries {
        match v {
            VdfValue::Str(s) => {
                out.push_str(&pad);
                out.push('"');
                out.push_str(&escape_vdf_str(k));
                out.push_str("\"\t\t\"");
                out.push_str(&escape_vdf_str(s));
                out.push_str("\"\n");
            }
            VdfValue::Obj(child) => {
                out.push_str(&pad);
                out.push('"');
                out.push_str(&escape_vdf_str(k));
                out.push_str("\"\n");
                out.push_str(&pad);
                out.push_str("{\n");
                write_object(child, indent + 1, out);
                out.push_str(&pad);
                out.push_str("}\n");
            }
        }
    }
}

pub fn serialize_vdf(root: &VdfObject) -> String {
    let mut out = String::new();
    write_object(root, 0, &mut out);
    out
}
