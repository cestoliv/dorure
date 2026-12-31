//! The client as an app uses it, before its first sync.

use dorure_core::sync::{Client, Error, TaskQuery};
use dorure_domain::NewLabel;
use uuid::Uuid;

#[test]
fn a_new_store_is_empty_and_opens_again() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dorure.db").display().to_string();
    for _ in 0..2 {
        let client = Client::open(path.clone(), "http://localhost".into(), "dct_a".into()).unwrap();
        assert_eq!(client.workspaces().unwrap(), []);
        assert_eq!(client.tasks(TaskQuery::default()).unwrap(), []);
        assert_eq!(client.rejections().unwrap(), []);
        assert_eq!(client.pending_count().unwrap(), 0);
        assert_eq!(client.me(Uuid::from_u128(1)).unwrap(), None);
        for text in ["milk", "\"", "*", "AND", "(", "", "\u{1f389}"] {
            assert_eq!(client.search(text.into(), 10).unwrap(), [], "{text}");
        }
    }
}

#[test]
fn an_unknown_workspace_takes_no_change() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dorure.db").display().to_string();
    let client = Client::open(path, "http://localhost".into(), "dct_a".into()).unwrap();
    let label = NewLabel {
        name: "Shop".into(),
        color: None,
        prompt: String::new(),
        scope_project_ids: vec![],
    };
    let refused = client.create_label(Uuid::from_u128(1), label);
    assert_eq!(refused, Err(Error::NotFound));
    assert_eq!(client.pending_count().unwrap(), 0);
}

#[test]
fn a_file_that_is_no_store_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().display().to_string();
    let opened = Client::open(path, "http://localhost".into(), "dct_a".into());
    assert!(matches!(opened, Err(Error::Storage { .. })));
}
