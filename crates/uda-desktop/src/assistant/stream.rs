//! Assemble OpenAI-compatible SSE deltas. Only complete tool messages reach dispatch.
use super::*;
use std::io::{BufRead, BufReader, Read};

pub(super) fn decode(
    reader: impl Read,
    publish: &mut dyn FnMut(&str) -> bool,
) -> Result<Value, String> {
    let mut msg = json!({"role":"assistant","content":""});
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut calls = std::collections::BTreeMap::<usize, (String, String, String)>::new();
    let mut finish = None;
    let mut data = String::new();
    let mut reader = BufReader::new(reader.take(2_097_153));
    let mut line = String::new();
    let mut bytes = 0;
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| match e.kind() {
            std::io::ErrorKind::TimedOut => {
                "OpenCode Go stream timed out. Retry the request.".to_owned()
            }
            kind => format!("OpenCode Go stream interrupted ({kind:?}). Retry the request."),
        })?;
        bytes += n;
        if bytes > 2_097_152 {
            return Err("Response exceeded 2 MB".into());
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(s) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n')
            }
            data.push_str(s.strip_prefix(' ').unwrap_or(s));
            continue;
        }
        if !line.is_empty() {
            continue;
        }
        if data.is_empty() && n == 0 {
            break;
        }
        if data.is_empty() {
            continue;
        }
        if data.trim() == "[DONE]" {
            break;
        }
        let v: Value = serde_json::from_str(&data).map_err(|_| "Invalid stream event")?;
        data.clear();
        if v.get("error").is_some() {
            return Err("Provider returned a stream error".into());
        }
        let c = &v["choices"][0];
        if c.is_null() || c["index"].as_u64().unwrap_or(0) != 0 {
            continue;
        }
        if finish.is_some() {
            return Err("Unexpected data after final event".into());
        }
        let delta = &c["delta"];
        if let Some(s) = delta["content"].as_str() {
            content.push_str(s);
            if content.len() > 32000 {
                return Err("Answer too long. Try a narrower question.".into());
            }
            if !publish(s) {
                return Err("Stopped".into());
            }
        }
        if let Some(s) = delta["reasoning_content"].as_str() {
            reasoning.push_str(s)
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            let index = call["index"]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or("Invalid tool index")?;
            let (id, name, args) = calls.entry(index).or_default();
            if let Some(s) = call["id"].as_str() {
                if !id.is_empty() && id != s {
                    return Err("Tool ID changed mid-stream".into());
                }
                *id = s.into();
            }
            if let Some(s) = call["function"]["name"].as_str() {
                name.push_str(s)
            }
            if let Some(s) = call["function"]["arguments"].as_str() {
                args.push_str(s)
            }
            if id.len() > 256 || name.len() > 64 || args.len() > 2048 {
                return Err("Oversized tool request".into());
            }
        }
        if let Some(s) = c["finish_reason"].as_str() {
            finish = Some(s.to_owned());
        }
    }
    msg["content"] = json!(content);
    if !reasoning.is_empty() {
        msg["reasoning_content"] = json!(reasoning);
    }
    match finish.as_deref() {
        Some("stop") if calls.is_empty() => Ok(msg),
        Some("tool_calls") if !calls.is_empty() => {
            let mut ids = std::collections::BTreeSet::new();
            let mut out = vec![];
            for (i, (id, name, args)) in calls {
                if i != out.len()
                    || id.is_empty()
                    || name.is_empty()
                    || !ids.insert(id.clone())
                    || !serde_json::from_str::<Value>(&args).is_ok_and(|v| v.is_object())
                {
                    return Err("Incomplete tool request".into());
                }
                out.push(
                    json!({"id":id,"type":"function","function":{"name":name,"arguments":args}}),
                );
            }
            msg["tool_calls"] = Value::Array(out);
            Ok(msg)
        }
        _ => Err("Incomplete stream. No pending actions were executed.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(delta: Value, reason: Value) -> String {
        format!(
            "data: {}\r\n\r\n",
            json!({"choices":[{"delta":delta,"finish_reason":reason}]})
        )
    }
    #[test]
    fn fragments_and_interleaved_calls() {
        let wire = event(
            json!({"reasoning_content":"private","content":"Δ"}),
            Value::Null,
        ) + &event(
            json!({"tool_calls":[{"index":1,"id":"b","function":{"name":"cfg","arguments":"{}"}},{"index":0,"id":"a","function":{"name":"deco","arguments":"{"}}]}),
            Value::Null,
        ) + &event(
            json!({"tool_calls":[{"index":0,"function":{"name":"mpile","arguments":"}"}}]}),
            json!("tool_calls"),
        ) + "data: [DONE]\n\n";
        let mut visible = String::new();
        let m = decode(wire.as_bytes(), &mut |s| {
            visible.push_str(s);
            true
        })
        .unwrap();
        assert_eq!(visible, "Δ");
        assert_eq!(m["tool_calls"][0]["function"]["name"], "decompile");
        assert_eq!(m["tool_calls"][1]["id"], "b");
        assert!(decode(wire.as_bytes(), &mut |_| false).is_err());
    }
    #[test]
    fn unfinished_stream_is_never_dispatched() {
        let partial = event(
            json!({"tool_calls":[{"index":0,"id":"a","function":{"name":"jump","arguments":"{}"}}]}),
            Value::Null,
        );
        assert!(decode(partial.as_bytes(), &mut |_| true).is_err());
        let complete = event(json!({"content":"ok"}), json!("stop"));
        assert_eq!(
            decode(complete.as_bytes(), &mut |_| true).unwrap()["content"],
            "ok"
        );
    }
}
