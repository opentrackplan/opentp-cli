use crate::{
    config::{plan::Plan, tracker, validate::validate_config},
    diagnostics::Log,
    parser::{
        self,
        edit::{quote, set_event_key},
    },
};
use std::fs;

pub fn run(plan: &mut Plan, log: Log) {
    if !validate_config(&plan.config, &plan.walk).is_empty() {
        log.error("Event keys were not fixed: opentp.yaml has configuration errors");
        return;
    }
    if !plan.keygen_errors.is_empty() {
        log.error("Event keys were not fixed: keygen in opentp.cli.yaml has problems");
        return;
    }
    if !tracker::resolve(
        &plan.settings["tracker"],
        &plan.config,
        &plan.tracker_origin,
    )
    .problems
    .is_empty()
    {
        log.error("Event keys were not fixed: tracker in opentp.cli.yaml has problems");
        return;
    }
    let mut fixed = 0;
    for event in &mut plan.events {
        let file = quote(&event.path);
        let Some(expected) = &event.expected else {
            log.error(format!("Expected key could not be generated (check keygen.template and keygen.transforms in opentp.cli.yaml) file={file} reason={}",quote(event.key_error.as_deref().unwrap_or_default())));
            continue;
        };
        if &event.key == expected {
            continue;
        }
        let src = match fs::read_to_string(&event.file) {
            Ok(src) => src,
            Err(e) => {
                log.error(format!("Failed to fix event file={file} error={e}"));
                continue;
            }
        };
        if !parser::parse(&src).is_ok_and(|d| d.value == event.doc) {
            log.warn(format!(
                "Event key was not fixed: the file changed during validation file={file}"
            ));
            continue;
        }
        let edited = match set_event_key(&src, expected) {
            Ok(value) => value,
            Err(reason) => {
                log.warn(format!("Event key was not fixed: event.key cannot be changed alone in this file (edit it by hand) file={file} reason={}",quote(&reason)));
                continue;
            }
        };
        if let Err(e) = parser::write::checked(&event.file, Some(src.as_bytes()), edited.as_bytes())
        {
            log.error(format!("Failed to fix event file={file} error={e}"));
            continue;
        }
        event.key.clone_from(expected);
        event.doc["event"]["key"] = expected.clone().into();
        fixed += 1;
        log.info(format!("Fixed event key file={file}"))
    }
    if fixed > 0 {
        log.info(format!("Events fixed count={fixed}"))
    }
}
