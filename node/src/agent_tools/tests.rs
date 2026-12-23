use super::*;

#[test]
fn the_job_is_found_in_create_jobs_words() {
    assert_eq!(job_id("id: job_812\nkind: resolve.plan\nstate: queued"), Some(812));
    assert_eq!(job_id("kind: x\n  id: job_5 \n"), Some(5));
    assert_eq!(job_id("state: queued"), None);
    assert_eq!(job_id("id: file_3"), None);
}

#[test]
fn a_result_is_its_text_else_its_json_else_the_message() {
    let ended = |result: Option<Value>| Ended { status: "done".into(), message: "resolve.plan".into(), result };
    assert_eq!(result_text(&ended(Some(json!({"text": "planned 3 cuts", "n": 3})))), "planned 3 cuts");
    assert_eq!(result_text(&ended(Some(json!({"n": 3})))), "{\n  \"n\": 3\n}");
    assert_eq!(result_text(&ended(None)), "resolve.plan");
    let long = result_text(&ended(Some(json!({"text": "x".repeat(MAX_TEXT + 5)}))));
    assert!(long.ends_with("(cut at 100000 characters)"));
}

#[tokio::test]
async fn a_wait_hears_a_job_that_ends_before_or_after_it_starts_and_gives_up_at_its_limit() {
    ended(9_000_001, "done", "ok", Some(&json!({"text": "early"})));
    let got = wait_for(9_000_001, Duration::from_secs(1)).await.unwrap();
    assert_eq!(got.result, Some(json!({"text": "early"})));
    let waiting = tokio::spawn(wait_for(9_000_002, Duration::from_secs(5)));
    tokio::time::sleep(Duration::from_millis(50)).await;
    ended(9_000_002, "failed", "no", None);
    assert_eq!(waiting.await.unwrap().unwrap().status, "failed");
    assert!(wait_for(9_000_003, Duration::from_millis(50)).await.is_none());
    // a resumable job back in the queue isn't over
    ended(9_000_004, "queued", "again", None);
    assert!(wait_for(9_000_004, Duration::from_millis(50)).await.is_none());
}

#[test]
fn what_this_node_added_to_a_list_is_known_again() {
    assert!(is_served(&json!({"name": "resolve_plan", "_meta": {MARK: "node"}})));
    assert!(!is_served(&json!({"name": "create_post"})));
}

#[test]
fn get_jobs_job_is_how_it_ended_once_its_over() {
    let job =
        |state: &str| json!({"id": "job_9", "state": state, "message": "why", "result": {"extension": {"text": "t"}}});
    let done = ended_as(&job("STATE_DONE")).unwrap();
    assert_eq!((done.status.as_str(), done.message.as_str(), done.result), ("done", "why", Some(json!({"text": "t"}))));
    assert_eq!(ended_as(&job("STATE_FAILED")).unwrap().status, "failed");
    assert_eq!(
        ended_as(&json!({"state": "STATE_CANCELLED"})).unwrap(),
        Ended { status: "cancelled".into(), message: String::new(), result: None }
    );
    assert!(ended_as(&job("STATE_RUNNING")).is_none() && ended_as(&job("STATE_QUEUED")).is_none());
    assert!(ended_as(&json!({})).is_none());
}
