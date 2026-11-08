//! VEL-44: the process's lock holds every client in it, one made without being told included, and can't be loosened.
//! (Its own test binary: the lock is the process's.)

use pointman_client::{Client, Error, Writes, lock_process};
use serde_json::{Value, json};

#[test]
fn the_process_lock_holds_every_client_and_never_loosens() {
    assert_eq!(Client::new("http://127.0.0.1:9", "tok").writes(), Writes::All, "before the lock");
    lock_process(Writes::None).unwrap();
    assert_eq!(lock_process(Writes::All), Err(Writes::None), "once only");
    let c = Client::new("http://127.0.0.1:9", "tok");
    assert_eq!(c.writes(), Writes::None);
    let e = futures::executor::block_on(c.call::<Value, Value>("CreatePost", &json!({"workspace": {"id": "ws_1"}, "thread": {"id": "thr_1"}})));
    assert!(matches!(e, Err(Error::Withheld(_))), "{e:?}");
    assert_eq!(c.with_writes(Writes::Thread("thr_1".into())).writes(), Writes::None);
}
