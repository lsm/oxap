use std::error::Error;

use futures::executor::block_on;
use oxap_adapter::memory::{Config, Memory};
use oxap_adapter::{Adapter, OpenRequest, SubmitRequest, CONTROL_UNSATISFIABLE};
use oxap_protocol::*;

fn main() -> Result<(), Box<dyn Error>> {
    let memory = Memory::new(Config::default());
    let descriptor = block_on(memory.probe())?;
    assert_eq!(
        descriptor.capabilities.features[FEATURE_SKILLS_LIST].level,
        SupportLevel::EMULATED
    );
    assert_eq!(
        descriptor.capabilities.features[FEATURE_SKILL_SELECTION].scope,
        SCOPE_RUN
    );
    let session_id = SessionId::from("verify-skills");
    let session = block_on(memory.open(OpenRequest {
        session_id: session_id.clone(),
        participant: Participant {
            id: "verify".into(),
            ..Participant::default()
        },
        ..OpenRequest::default()
    }))?;
    let lister = session.skill_lister().ok_or("missing skill lister")?;
    let list = |stage, enabled| -> Result<(), Box<dyn Error>> {
        let catalog = block_on(lister.skills(SkillsListRequest {
            session_id: session_id.clone(),
            ..SkillsListRequest::default()
        }))?;
        assert_eq!(catalog.revision, descriptor.capability_revision);
        assert_eq!(catalog.skills.session_id, session_id);
        let skills: Vec<_> = catalog
            .skills
            .skills
            .iter()
            .map(|skill| (skill.name.as_str(), skill.enabled))
            .collect();
        assert_eq!(
            skills,
            [("scripted_skill", enabled), ("inactive_skill", false)]
        );
        println!("{stage}: {skills:?} {}", catalog.revision);
        Ok(())
    };
    let submit = |id: &str, request| {
        block_on(session.submit(SubmitRequest {
            envelope_id: id.into(),
            request,
        }))
    };
    let message: OpenMessage = serde_json::from_str(
        r#"{"messages":[{"role":"user","content":"verify skills"}],"delivery":"auto","skill_choice":{"disallowed":["scripted_skill","unknown"]}}"#,
    )?;
    list("idle", true)?;
    let mut request = message.submit(session_id.clone());
    let (unrestricted, _events) = submit(
        "unrestricted",
        MessageSubmitRequest {
            skill_choice: None,
            ..request.clone()
        },
    )?;
    let unrestricted_run = unrestricted.run_id.ok_or("missing run")?;
    request.delivery = RequestedDeliveryMode::QUEUE;
    let (queued, _events) = submit("queued", request.clone())?;
    assert_eq!(queued.admission, Admission::QUEUED);
    list("queued", true)?;
    block_on(session.cancel(unrestricted_run))?;
    let selected_run = queued.run_id.ok_or("missing queued run")?;
    list("started", false)?;
    request.delivery = RequestedDeliveryMode::STEER;
    request.target_run_id = Some(selected_run.clone());
    match submit("steer", request) {
        Err(oxap_adapter::Error::UnsupportedControl(refused)) => {
            assert_eq!(refused.feature, FEATURE_SKILL_SELECTION);
            assert_eq!(refused.reason, CONTROL_UNSATISFIABLE);
            println!("steer: {} {}", refused.feature, refused.reason);
        }
        _ => return Err("expected a skill selection refusal".into()),
    }
    block_on(session.cancel(selected_run))?;
    list("settled", true)?;
    block_on(session.close())?;
    println!("PASS memory skills: 4 catalogs, 1 refusal");
    Ok(())
}
