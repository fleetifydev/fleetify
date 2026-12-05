use super::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

fn bash(command: &str) -> PromptSpec {
    let mut fields = serde_json::Map::new();
    fields.insert("command".into(), json!(command));
    PromptSpec {
        wire_type: "tool_permission_request".into(),
        id: None,
        tool_name: "Bash".into(),
        fields,
        subject: json!({"command": command}),
        auto_key: Some("Bash".into()),
    }
}
fn catch() -> (Resolver, Arc<Mutex<Vec<Option<Value>>>>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&got);
    (Box::new(move |a| sink.lock().unwrap().push(a)), got)
}

#[test]
fn the_digest_ignores_key_order_and_follows_the_request() {
    let a = request_digest("t", "Bash", &json!({"a":1,"b":{"c":2,"d":3}}));
    let b = request_digest("t", "Bash", &json!({"b":{"d":3,"c":2},"a":1}));
    assert_eq!(a, b);
    assert_eq!(a.len(), 64);
    assert_ne!(
        a,
        request_digest("t", "Bash", &json!({"a":1,"b":{"c":2,"d":4}}))
    );
    assert_ne!(
        a,
        request_digest("t", "Edit", &json!({"a":1,"b":{"c":2,"d":3}}))
    );
}

#[test]
fn an_asked_prompt_carries_what_the_dialog_shows() {
    let mut p = Prompts::default();
    let (resolve, _) = catch();
    let Opened::Asked { id, digest, frame } = p.open(bash("ls"), resolve) else {
        panic!("auto")
    };
    assert_eq!(
        frame,
        json!({"type":"tool_permission_request","id":id,"digest":digest,
                                 "tool_name":"Bash","command":"ls"})
    );
    assert_eq!(p.pending(), 1);
}

#[test]
fn an_answer_applies_only_to_the_request_it_was_shown_for() {
    let mut p = Prompts::default();
    let (resolve, got) = catch();
    let Opened::Asked { id, digest, .. } = p.open(bash("rm -rf scratch"), resolve) else {
        panic!()
    };
    let other = request_digest("tool_permission_request", "Bash", &json!({"command":"ls"}));
    assert_eq!(
        p.answer(&id, &other, json!({"approved":true}), None),
        Err(RejectReason::DigestMismatch)
    );
    assert_eq!(p.pending(), 1, "still waiting for its own answer");
    assert_eq!(
        p.answer(&id, &digest, json!({"approved":true}), None),
        Ok(())
    );
    assert_eq!(*got.lock().unwrap(), [Some(json!({"approved":true}))]);
    assert_eq!(
        p.answer(&id, &digest, json!({"approved":true}), None),
        Err(RejectReason::UnknownPrompt)
    );
}

#[test]
fn always_allow_answers_the_next_request_for_that_tool() {
    let mut p = Prompts::default();
    let (resolve, _) = catch();
    let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
        panic!()
    };
    p.answer(&id, &digest, json!({"approved":true}), Some("Bash"))
        .unwrap();
    let (resolve, got) = catch();
    assert!(matches!(p.open(bash("pwd"), resolve), Opened::Auto { .. }));
    assert_eq!(
        *got.lock().unwrap(),
        [Some(json!({"approved":true,"auto":true}))]
    );
}

#[test]
fn always_allow_naming_another_tool_than_the_prompts_records_nothing() {
    let edit = |path: &str| PromptSpec {
        tool_name: "Edit".into(),
        subject: json!({"path": path}),
        auto_key: Some("Edit".into()),
        ..bash(path)
    };
    let mut p = Prompts::default();
    let (resolve, _) = catch();
    let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
        panic!("auto")
    };
    p.answer(&id, &digest, json!({"approved":true}), Some("Edit"))
        .unwrap();
    let (resolve, _) = catch();
    assert!(
        matches!(p.open(edit("main.rs"), resolve), Opened::Asked { .. }),
        "the person was shown a Bash prompt, not an Edit one"
    );
    let (resolve, _) = catch();
    assert!(matches!(p.open(bash("pwd"), resolve), Opened::Asked { .. }));
}

#[test]
fn a_denial_is_never_remembered_as_always() {
    let mut p = Prompts::default();
    let (resolve, _) = catch();
    let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
        panic!()
    };
    p.answer(&id, &digest, json!({"approved":false}), Some("Bash"))
        .unwrap();
    let (resolve, _) = catch();
    assert!(matches!(p.open(bash("pwd"), resolve), Opened::Asked { .. }));
}

#[test]
fn cancelling_resolves_every_waiting_prompt_with_none() {
    let mut p = Prompts::default();
    let (resolve, got) = catch();
    let Opened::Asked { id, .. } = p.open(bash("ls"), resolve) else {
        panic!()
    };
    assert_eq!(p.cancel_all(), [id]);
    assert_eq!(*got.lock().unwrap(), [None]);
    assert_eq!(p.pending(), 0);
}

#[test]
fn a_remembered_decision_is_applied_once_to_the_same_request_only() {
    let mut p = Prompts::default();
    let digest = request_digest(
        "tool_permission_request",
        "Bash",
        &json!({"command":"make"}),
    );
    p.remember(vec![Remembered {
        digest,
        answer: json!({"approved":true}),
    }]);
    let (resolve, _) = catch();
    assert!(
        matches!(p.open(bash("make install"), resolve), Opened::Asked { .. }),
        "a different request asks"
    );
    let (resolve, got) = catch();
    assert!(matches!(p.open(bash("make"), resolve), Opened::Auto { .. }));
    assert_eq!(*got.lock().unwrap(), [Some(json!({"approved":true}))]);
    let (resolve, _) = catch();
    assert!(
        matches!(p.open(bash("make"), resolve), Opened::Asked { .. }),
        "used up"
    );
}

#[test]
fn the_digest_is_the_sha256_of_the_type_the_tool_and_the_sorted_subject() {
    // printf 't\nBash\n{"a":"x","b":[{"c":2,"d":1}]}' | sha256sum
    let digest = request_digest("t", "Bash", &json!({"b":[{"d":1,"c":2}],"a":"x"}));
    assert_eq!(
        digest,
        "f11e7405c2dd0ff8d226b087a9b809de7082aa136f81289920ca78c65f3da142"
    );
}

#[test]
fn a_field_never_replaces_the_frames_own_keys() {
    let mut p = Prompts::default();
    let mut spec = bash("ls");
    for key in ["type", "id", "digest", "tool_name"] {
        spec.fields.insert(key.into(), json!("from the request"));
    }
    let (resolve, _) = catch();
    let Opened::Asked { id, digest, frame } = p.open(spec, resolve) else {
        panic!("auto")
    };
    assert_eq!(
        frame,
        json!({"type":"tool_permission_request","id":id,"digest":digest,
                                 "tool_name":"Bash","command":"ls"})
    );
}

#[test]
fn a_request_with_its_own_id_is_shown_under_it_and_replaces_one_still_open() {
    let question = |text: &str| {
        let mut fields = serde_json::Map::new();
        fields.insert("question".into(), json!(text));
        PromptSpec {
            wire_type: "ask_user_question".into(),
            id: Some("q1".into()),
            tool_name: String::new(),
            fields,
            subject: json!({"question": text}),
            auto_key: None,
        }
    };
    let mut p = Prompts::default();
    let (first, got_first) = catch();
    let Opened::Asked { id, digest, frame } = p.open(question("Which one?"), first) else {
        panic!("auto")
    };
    assert_eq!(id, "q1");
    assert_eq!(
        frame,
        json!({"type":"ask_user_question","id":"q1","digest":digest,"question":"Which one?"}),
        "no tool_name without a tool"
    );
    let (second, got_second) = catch();
    let Opened::Asked { digest: newer, .. } = p.open(question("Which two?"), second) else {
        panic!("auto")
    };
    assert_eq!(
        *got_first.lock().unwrap(),
        [None],
        "the first was cancelled"
    );
    assert_eq!(p.pending(), 1);
    assert_eq!(
        p.answer("q1", &digest, json!({"answer":1}), None),
        Err(RejectReason::DigestMismatch)
    );
    assert_eq!(p.answer("q1", &newer, json!({"answer":2}), None), Ok(()));
    assert_eq!(*got_second.lock().unwrap(), [Some(json!({"answer":2}))]);
}

#[test]
fn remembering_again_replaces_the_decisions_not_yet_used() {
    let mut p = Prompts::default();
    let make = request_digest(
        "tool_permission_request",
        "Bash",
        &json!({"command":"make"}),
    );
    let test = request_digest(
        "tool_permission_request",
        "Bash",
        &json!({"command":"make test"}),
    );
    p.remember(vec![Remembered {
        digest: make,
        answer: json!({"approved":true}),
    }]);
    p.remember(vec![Remembered {
        digest: test.clone(),
        answer: json!({"approved":false}),
    }]);
    let (resolve, _) = catch();
    assert!(
        matches!(p.open(bash("make"), resolve), Opened::Asked { .. }),
        "the first set was replaced"
    );
    let (resolve, got) = catch();
    assert_eq!(
        p.open(bash("make test"), resolve),
        Opened::Auto {
            digest: test,
            answer: json!({"approved":false})
        }
    );
    assert_eq!(*got.lock().unwrap(), [Some(json!({"approved":false}))]);
}

#[test]
fn a_remembered_decision_comes_before_always_allow() {
    let mut p = Prompts::default();
    let (resolve, _) = catch();
    let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
        panic!("auto")
    };
    p.answer(&id, &digest, json!({"approved":true}), Some("Bash"))
        .unwrap();
    let rm = request_digest(
        "tool_permission_request",
        "Bash",
        &json!({"command":"rm -rf scratch"}),
    );
    p.remember(vec![Remembered {
        digest: rm.clone(),
        answer: json!({"approved":false}),
    }]);
    let (resolve, _) = catch();
    assert_eq!(
        p.open(bash("rm -rf scratch"), resolve),
        Opened::Auto {
            digest: rm.clone(),
            answer: json!({"approved":false})
        },
        "the decision on this very request"
    );
    let (resolve, _) = catch();
    assert_eq!(
        p.open(bash("rm -rf scratch"), resolve),
        Opened::Auto {
            digest: rm,
            answer: json!({"approved":true,"auto":true})
        },
        "then always allow"
    );
}

#[test]
fn always_allow_with_no_tool_name_is_not_kept() {
    let mut p = Prompts::default();
    let (resolve, _) = catch();
    let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
        panic!("auto")
    };
    p.answer(&id, &digest, json!({"approved":true}), Some(""))
        .unwrap();
    let unnamed = PromptSpec {
        auto_key: Some(String::new()),
        ..bash("pwd")
    };
    let (resolve, _) = catch();
    assert!(matches!(p.open(unnamed, resolve), Opened::Asked { .. }));
}
