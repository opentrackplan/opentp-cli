use super::super::{State, aggregate::Stats, config::Request, window::Window};
use super::*;
use crate::{
    cli::{Command, Options},
    diagnostics::Log,
    matching::prepared::Prepared,
    snapshot::Snapshot,
};
use krafka::ConsumerRecord;
use serde_json::Value;
use std::{fs, path::Path};

const SILVER: &str = include_str!("../../../tests/data/silver/silver.jsonl");

fn setup() -> (Snapshot, Request) {
    let dir = Path::new("tests/data/silver");
    let cli = Options {
        command: Command::Coverage,
        root: dir.join("plan"),
        cli_config: Some(dir.join("coverage.example.yaml")),
        ..Default::default()
    };
    let s = Snapshot::inspect(&cli, Log::new("fatal", false).unwrap()).unwrap();
    let mut req = Request::new(&s, &cli).unwrap();
    req.source = Source::Kafka {
        connection: "test".into(),
        topic: "silver".into(),
        start: None,
        since: None,
    };
    (s, req)
}
fn state() -> State {
    State {
        started: 1000,
        sequence: 0,
        totals: Stats::default(),
        window: None,
    }
}
fn cursor(start: i64, end: i64) -> position::Cursor {
    position::Cursor {
        low: start,
        start,
        next: start,
        end: Some(end),
        visible: end,
        epoch: Some(1),
    }
}
fn record(id: i32, offset: i64, line: usize) -> ConsumerRecord {
    let data = SILVER.lines().nth(line - 1).unwrap().as_bytes();
    ConsumerRecord::new(
        "silver",
        id,
        offset,
        Some(b"SECRET_MARKER".to_vec().into()),
        Some(data.to_vec().into()),
    )
}
#[test]
fn all_legal_crash_cuts_converge_without_skipping_in_flight_records() {
    let (snap, req) = setup();
    let plan = Prepared::new(&snap, &req.routing.targets);
    let trace: Value =
        serde_json::from_str(include_str!("../../../tests/data/silver/kafka-trace.json")).unwrap();
    let expected: Value =
        serde_json::from_str(include_str!("../../../tests/data/silver/expected.json")).unwrap();
    let mut cut = Cut {
        partitions: Default::default(),
        lower: None,
        upper: None,
    };
    let mut rows = vec![];
    for part in trace["partitions"].as_array().unwrap() {
        let id = part["id"].as_i64().unwrap() as i32;
        let number = |x: &Value| x.as_str().unwrap().parse::<i64>().unwrap();
        let start = number(&part["start"]);
        let end = number(&part["end"]);
        cut.partitions.insert(id, cursor(start, end));
        for row in part["rows"].as_array().unwrap() {
            let offset = number(&row[0]);
            if (start..end).contains(&offset) {
                rows.push((id, offset, row[1].as_u64().unwrap() as usize));
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.json");
    let cp = Checkpoint::open(&path).unwrap();
    let mut trials = 0;
    for workers in [1, 2, 4] {
        std::thread::scope(|scope| {
            let mut workers = Workers::spawn(scope, &plan, &req.routing, workers);
            let mut sample = None;
            for a in 120..=125 {
                for b in 450..=462 {
                    for c in 700..=708 {
                        let after = [a, b, c, 910];
                        let mut saved = state();
                        let mut left = vec![];
                        let mut right = vec![];
                        for &(id, offset, line) in &rows {
                            if offset < after[id as usize] {
                                left.push(record(id, offset, line));
                            } else {
                                right.push(record(id, offset, line));
                            }
                        }
                        for p in cut.partitions.values_mut() {
                            p.next = p.start;
                        }
                        let prefix = workers.process(left, &cut, 100, 10_000).unwrap();
                        saved.apply(&prefix.delta, 10_000).unwrap();
                        for (&id, p) in &mut cut.partitions {
                            p.next = after[id as usize];
                        }
                        if after == [121, 455, 703, 910] {
                            assert_eq!(saved.totals.traffic.records, 8);
                            assert_eq!(saved.totals.traffic.matched_current, 2);
                            cp.save("one", &cut, &saved).unwrap();
                            // A poll delivered four more messages. Lose its
                            // acknowledgements and reload the last durable cut.
                            let discarded = workers
                                .process(
                                    vec![
                                        record(0, 122, 2),
                                        record(1, 457, 8),
                                        record(1, 458, 9),
                                        record(2, 705, 14),
                                    ],
                                    &cut,
                                    100,
                                    10_000,
                                )
                                .unwrap();
                            saved.apply(&discarded.delta, 10_000).unwrap();
                            assert_eq!(saved.totals.traffic.records, 12);
                            let checkpoint = cp.read().unwrap().unwrap();
                            cut = checkpoint.cut;
                            saved = checkpoint.state;
                            assert_eq!(saved.totals.traffic.records, 8);
                        }
                        let suffix = workers.process(right, &cut, 100, 10_000).unwrap();
                        saved.apply(&suffix.delta, 10_000).unwrap();
                        saved.totals.validate(&plan, 3).unwrap();
                        assert_eq!(json!(saved.totals.traffic), expected["traffic"]);
                        let digest = digest(&saved.totals).unwrap();
                        assert_eq!(&digest, sample.get_or_insert(digest.clone()));
                        trials += 1;
                    }
                }
            }
        });
    }
    assert_eq!(trials, 3 * 702);
    let bytes = fs::read_to_string(path).unwrap();
    assert!(!bytes.contains("SECRET_MARKER") && !bytes.contains("NEVER_RETURN_THIS"));
}

#[test]
fn committed_half_open_bounds_timestamps_lag_and_invalid_maps() {
    let (_, mut req) = setup();
    assert!(Range::parse(&req, 60_000, false).is_err());
    req.options.since = Some("10s".into());
    let timed = Range::parse(&req, 60_000, false).unwrap();
    let mut cut = Cut::new(&timed);
    assert!(!cut.selected_time(49_999).unwrap());
    assert!(cut.selected_time(50_000).unwrap());
    assert!(cut.selected_time(59_999).unwrap());
    assert!(!cut.selected_time(60_000).unwrap());
    assert!(cut.selected_time(-1).is_err());
    assert!(timed.initial(0, 500, 700, Some(-1)).unwrap().done());
    assert!(timed.initial(0, 500, 700, Some(300)).is_err());
    assert!(Range::parse(&req, 60_000, true).is_err());
    req.options.since = None;
    req.options.partitions = Some("0,1".into());
    req.options.from = Some("0=500,1=800".into());
    req.options.until = Some("0=500,1=900".into());
    let ids = BTreeSet::from([0, 1, 2]);
    let finite = Range::parse(&req, 60_000, false).unwrap();
    assert_eq!(finite.select(&ids).unwrap(), BTreeSet::from([0, 1]));
    assert!(finite.initial(0, 500, 700, None).unwrap().done());
    assert!(finite.initial(1, 801, 901, None).is_err());
    assert!(finite.initial(1, 800, 899, None).is_err());
    let p = finite.initial(1, 790, 910, None).unwrap();
    assert_eq!(p.clamp(920), 900);
    assert!(p.validate(1, 801, 910).is_err());
    assert!(p.validate(1, 790, 899).is_err());
    cut.partitions.insert(1, p);
    let mut report = json!({});
    cut.report(&mut report);
    assert_eq!(report["partitions"][0]["lagOffsets"], "110");
    for raw in [
        "0=7",
        "1=8,0=9,2=1",
        "0=-1",
        "0=3,00=4",
        "0=abc",
        "0=1,",
        "latest",
        "2=99999999999999999999999",
    ] {
        req.options.from = Some(raw.into());
        assert!(
            Range::parse(&req, 60_000, false)
                .and_then(|r| r.select(&ids))
                .is_err(),
            "{raw}"
        );
    }
    req.options.until = None;
    req.options.from = None;
    req.options.follow = true;
    let live = Range::parse(&req, 60_000, false).unwrap();
    let c = live.initial(0, 100, 150, None).unwrap();
    assert_eq!((c.next, c.end), (150, None));
    for raw in ["1,1", "1,-2", "1,", ",", "", "2,3"] {
        req.options.partitions = Some(raw.into());
        assert!(
            Range::parse(&req, 60_000, false)
                .and_then(|r| r.select(&ids))
                .is_err()
        );
    }
}

#[test]
fn admission_limits_oversize_tombstones_time_filters_and_tail_gaps() {
    let (snap, req) = setup();
    let plan = Prepared::new(&snap, &req.routing.targets);
    let mut cut = Cut {
        lower: Some(100),
        upper: Some(200),
        partitions: Default::default(),
    };
    for i in 0..32 {
        cut.partitions.insert(i, cursor(5, 1000));
    }
    let timed = |id, offset, ts, line| {
        let mut msg = record(id, offset, line);
        msg.timestamp = ts;
        msg
    };
    std::thread::scope(|scope| {
        let mut workers = Workers::spawn(scope, &plan, &req.routing, 4);
        let mut records = vec![
            timed(0, 5, 105, 1),
            timed(1, 5, 200, 2),
            timed(0, 6, 99, 3),
            timed(1, 8, 105, 9),
            timed(2, 8, 100, 1),
            timed(0, 8, 101, 12),
        ];
        records[0].value = None;
        records[3].value = Some(Vec::new().into());
        records[4].value = Some(vec![0; 1_048_577].into());
        let poll = workers.process(records, &cut, 3, 200).unwrap();
        assert_eq!(poll.next, [(0, 7), (1, 9), (2, 9)].into());
        assert!(poll.limited);
        assert_eq!(poll.delta.traffic.malformed, 3);
        assert_eq!(poll.delta.diagnostics.filtered_by_time, 2);
        assert_eq!(
            json!(poll.delta.reasons),
            json!({"tombstone":1,"invalidJson":1,"oversize":1})
        );
        let poll = workers
            .process(
                vec![timed(0, 1001, 99, 1), timed(1, 999, 170, 7)],
                &cut,
                100,
                200,
            )
            .unwrap();
        assert_eq!(poll.next, [(0, 1000), (1, 1000)].into());
        assert_eq!(poll.delta.traffic.ambiguous, 1);
        assert!(
            workers
                .process(vec![record(0, 4, 1)], &cut, 10, 200)
                .is_err()
        );
        assert!(
            workers
                .process(vec![record(400, 5, 1)], &cut, 10, 200)
                .is_err()
        );
        let poll = workers
            .process(
                (5..=500).map(|offset| timed(1, offset, 130, 1)).collect(),
                &cut,
                129,
                200,
            )
            .unwrap();
        assert_eq!(poll.next[&1], 134);
        assert_eq!(poll.delta.traffic.records, 129);
        let large: Vec<_> = (0..32)
            .map(|id| {
                let mut r = timed(id, 5, 120, 1);
                r.value = Some(vec![b'!'; 800_000].into());
                r
            })
            .collect();
        let poll = workers.process(large, &cut, 100, 200).unwrap();
        assert_eq!(poll.delta.traffic.malformed, 32);
        assert!(workers.peak_bytes() <= 16 * 1024 * 1024);
    });
}

#[test]
fn checkpoint_is_exclusive_atomic_private_and_detects_tampering() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("nested/state.json");
    let cp = Checkpoint::open(&file).unwrap();
    assert!(Checkpoint::open(&file).is_err());
    assert!(cp.read().unwrap().is_none());
    let mut cut = Cut {
        lower: None,
        upper: None,
        partitions: Default::default(),
    };
    cut.partitions.insert(0, cursor(0, 90));
    let mut state = state();
    state.window = Some(Window::new(60, 1000));
    for seq in 0..3 {
        state.sequence = seq;
        cp.save("first", &cut, &state).unwrap();
        let saved = cp.read().unwrap().unwrap();
        assert_eq!(saved.state.sequence, seq);
        assert_eq!(saved.identity, "first");
    }
    let original = fs::read_to_string(&file).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // An open destination without FILE_SHARE_DELETE must reject
        // replacement. Keep the previous cut intact and reusable.
        let guard = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(cp.save("blocked", &cut, &state).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        drop(guard);
        cp.save("first", &cut, &state).unwrap();
        assert_eq!(cp.read().unwrap().unwrap().identity, "first");
    }
    for invalid in [
        original.replace("first", "other"),
        original.replace("\"format\":1", "\"format\":3"),
        original[..original.len() / 2].to_string(),
    ] {
        fs::write(&file, invalid).unwrap();
        assert!(cp.read().is_err());
    }
    drop(cp);
    let cp = Checkpoint::open(&file).unwrap();
    assert!(cp.read().is_err());
    for name in ["opentp.yaml", "event.YML", "x.lock"] {
        assert!(Checkpoint::open(&dir.path().join(name)).is_err());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
        let alias = dir.path().join("alias");
        symlink(&file, &alias).unwrap();
        assert!(Checkpoint::open(&alias).is_err());
        let lock = dir.path().join("candidate.lock");
        symlink(&file, &lock).unwrap();
        assert!(Checkpoint::open(&dir.path().join("candidate")).is_err());
    }
}

#[test]
fn offset_discovery_retries_only_whole_vectors_with_transient_leaders() {
    fn response(code: ErrorCode) -> krafka::Result<i64> {
        Err(krafka::KrafkaError::broker(code, "PRIVATE_SERVER_MESSAGE"))
    }
    let ids = BTreeSet::from([0, 1]);
    let read = |a, b, retry| {
        let answers = HashMap::from([(("t".into(), 0), a), (("t".into(), 1), b)]);
        offset_vector(answers, "t", &ids, -1, retry)
    };
    for code in [
        ErrorCode::FencedLeaderEpoch,
        ErrorCode::UnknownLeaderEpoch,
        ErrorCode::NotLeaderForPartition,
        ErrorCode::LeaderNotAvailable,
    ] {
        assert_eq!(read(Ok(7), response(code), true).unwrap(), None);
        let failure = read(Ok(7), response(code), false).unwrap_err();
        assert!(!failure.contains("PRIVATE_SERVER_MESSAGE"));
        let denied = read(
            response(code),
            response(ErrorCode::TopicAuthorizationFailed),
            true,
        );
        assert!(denied.unwrap_err().contains("access denied"));
    }
    let partial = HashMap::from([(("t".into(), 0), Ok(9))]);
    assert!(
        offset_vector(partial.clone(), "t", &ids, -2, true)
            .unwrap()
            .is_none()
    );
    assert!(offset_vector(partial, "t", &ids, -2, false).is_err());
    assert!(read(Ok(-1), Ok(8), true).is_err());
    assert_eq!(
        read(Ok(11), Ok(8), true).unwrap(),
        Some(Offsets::from([(0, 11), (1, 8)]))
    );
    let by_time = HashMap::from([(("t".into(), 0), Ok(-1)), (("t".into(), 1), Ok(9))]);
    assert_eq!(
        offset_vector(by_time, "t", &ids, 123, true).unwrap(),
        Some(Offsets::from([(0, -1), (1, 9)]))
    );
}
