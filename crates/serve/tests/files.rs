//! The stores of a directory over HTTP: their list, their files with ranges and caching, and the
//! refusal of paths out of the directory.
mod common;

use axum::http::StatusCode;
use clap::Parser;
use common::{fem_store, get, header, router, temp_dir, voxel_store, write};
use contracts::serve::{ServeMessage, StoreState};
use serve::ServeArgs;

#[tokio::test]
async fn stores_are_listed_with_format_written_and_state() {
    let dir = temp_dir();
    fem_store(dir.path(), "a", 2, 3);
    voxel_store(dir.path(), "b/c", 2, 2);
    fem_store(dir.path(), ".voxstrata-serve/runs/x", 1, 1);

    let listed = serve::list_stores(dir.path());
    let summary: Vec<_> = (listed.iter())
        .map(|s| {
            (
                s.path.as_str(),
                s.format.as_str(),
                s.written,
                s.times,
                s.state,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("a", "result/4", 2, 3, StoreState::Failed),
            ("b/c", "result/5", 2, 2, StoreState::Done),
        ]
    );

    let (status, _, body) = get(&router(dir.path()), "/api/stores", &[]).await;
    assert_eq!(status, StatusCode::OK);
    let message: ServeMessage = serde_json::from_slice(&body).expect("a serve-1 message");
    assert_eq!(message, ServeMessage::Stores { stores: listed });
}

/// A result/5 store holds no `written`: it is the leading output times at which every image the
/// study's `voxel.images` writes there has a level with a range, and every time once the run
/// ended.
#[test]
fn voxel_written_follows_the_schedule_and_the_end() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "v", 0, 3);
    let root_path = store.join("zarr.json");
    let mut root: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&root_path).expect("the root")).expect("JSON");
    root["attributes"]["voxstrata"]["fields"] = serde_json::json!(["c", "mri"]);
    // `c` at every time from level 1, `mri` at the first time only
    root["attributes"]["voxstrata"]["provenance"] = serde_json::json!({
        "settings": {"voxel": {"images": [
            {"images": ["c"], "level": 1},
            {"images": ["mri"], "times": [0.0]},
        ]}},
        "run": {"ended_utc": null},
    });
    write(&root_path, root.to_string().as_bytes());
    let level = |name: &str, k: u32, held: [bool; 3]| {
        let ranges: Vec<serde_json::Value> = (held.iter())
            .map(|&h| {
                if h {
                    serde_json::json!([0.0, 1.0])
                } else {
                    serde_json::Value::Null
                }
            })
            .collect();
        let level = serde_json::json!({"attributes": {"range": ranges}});
        write(
            &store.join(format!("fields/{name}/{k}/zarr.json")),
            level.to_string().as_bytes(),
        );
    };
    level("c", 0, [false; 3]);
    level("c", 1, [true, true, false]);
    level("mri", 0, [true, false, false]);
    let written = || serve::list_stores(dir.path())[0].written;
    assert_eq!(written(), 2);

    level("mri", 0, [false; 3]);
    assert_eq!(written(), 0);

    root["attributes"]["voxstrata"]["provenance"]["run"]["ended_utc"] =
        serde_json::json!("2026-12-17T00:00:00Z");
    write(&root_path, root.to_string().as_bytes());
    assert_eq!(written(), 3);
}

#[tokio::test]
async fn ranges_are_served() {
    let dir = temp_dir();
    let store = fem_store(dir.path(), "a", 1, 1);
    let bytes = b"0123456789";
    write(&store.join("fields/c/c/0/0"), bytes);
    let router = router(dir.path());
    let uri = "/stores/a/result.zarr/fields/c/c/0/0";

    let (status, headers, body) = get(&router, uri, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], bytes);
    assert_eq!(header(&headers, "accept-ranges"), "bytes");

    let (status, headers, body) = get(&router, uri, &[("range", "bytes=2-5")]).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&body[..], b"2345");
    assert_eq!(header(&headers, "content-range"), "bytes 2-5/10");
    assert_eq!(header(&headers, "content-length"), "4");

    let (status, headers, body) = get(&router, uri, &[("range", "bytes=-4")]).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&body[..], b"6789");
    assert_eq!(header(&headers, "content-range"), "bytes 6-9/10");

    let (status, headers, body) = get(&router, uri, &[("range", "bytes=7-")]).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&body[..], b"789");
    assert_eq!(header(&headers, "content-range"), "bytes 7-9/10");

    let (status, headers, _) = get(&router, uri, &[("range", "bytes=10-12")]).await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(header(&headers, "content-range"), "bytes */10");
}

#[tokio::test]
async fn final_files_are_immutable_and_others_revalidate() {
    const IMMUTABLE: &str = "public, max-age=31536000, immutable";
    let dir = temp_dir();
    let fem = fem_store(dir.path(), "fem", 2, 4);
    // the next output time being written: its chunk exists, `written` does not count it yet
    write(&fem.join("fields/c/c/2/0"), b"half");
    let voxel = voxel_store(dir.path(), "voxel", 2, 4);
    write(&voxel.join("fields/c/0/c/2/0/0/0"), b"half");
    let router = router(dir.path());

    let cases = [
        ("fem/result.zarr/fields/c/c/1/0", IMMUTABLE),
        ("fem/result.zarr/zarr.json", "no-cache"),
        ("fem/result.zarr/extents/fields/c/c/0/0", "no-cache"),
        ("fem/result.zarr/fields/c/c/2/0", "no-cache"),
        ("voxel/result.zarr/fields/c/0/c/1/0/0/0", IMMUTABLE),
        ("voxel/result.zarr/zarr.json", "no-cache"),
        ("voxel/result.zarr/fields/c/0/zarr.json", "no-cache"),
        ("voxel/result.zarr/fields/c/0/c/2/0/0/0", "no-cache"),
    ];
    for (path, cache) in cases {
        let uri = format!("/stores/{path}");
        let (status, headers, _) = get(&router, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(header(&headers, "cache-control"), cache, "{path}");
        header(&headers, "last-modified");
        let etag = header(&headers, "etag").to_string();
        assert!(etag.starts_with('"') && etag.ends_with('"'), "{etag}");

        let (status, headers, body) = get(&router, &uri, &[("if-none-match", &etag)]).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED, "{path}");
        assert_eq!(header(&headers, "etag"), etag, "{path}");
        assert!(body.is_empty(), "{path}");
    }
}

#[tokio::test]
async fn paths_outside_the_directory_are_refused() {
    let top = temp_dir();
    let dir = top.path().join("served");
    let secret = b"the bytes of a file outside the served directory";
    write(&top.path().join("secret.txt"), secret);
    let store = fem_store(&dir, "a", 1, 1);
    std::os::unix::fs::symlink(top.path().join("secret.txt"), store.join("link"))
        .expect("the symlink");
    let router = router(&dir);

    for uri in [
        "/stores/../secret.txt",
        "/stores/%2e%2e/secret.txt",
        "/stores/%2E%2E/secret.txt",
        "/stores/a/result.zarr/../../../secret.txt",
        "/stores/a/result.zarr/%2e%2e%2f%2e%2e%2f%2e%2e%2fsecret.txt",
        "/stores//etc/passwd",
        "/stores/%2fetc/passwd",
        "/stores/a/result.zarr/link",
        "/stores/a/result.zarr",
        "/stores/a/result.zarr/fields",
    ] {
        let (status, _, body) = get(&router, uri, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert!(
            !body.windows(secret.len()).any(|w| w == secret),
            "{uri} gave the outside file"
        );
    }
    assert_eq!(serve::resolve_inside(&dir, "../secret.txt"), None);
    assert_eq!(serve::resolve_inside(&dir, "/etc/passwd"), None);
    assert_eq!(serve::resolve_inside(&dir, "a/result.zarr/link"), None);

    // stores whose `result.zarr`, root or level metadata are links out of the directory: the
    // outside stores are neither listed nor read
    let symlink = |to: &std::path::Path, at: &std::path::Path| {
        std::fs::create_dir_all(at.parent().expect("a parent")).expect("the directories");
        std::os::unix::fs::symlink(to, at).expect("the symlink");
    };
    let elsewhere = fem_store(top.path(), "elsewhere", 7, 9);
    symlink(&elsewhere, &dir.join("b/result.zarr"));
    symlink(
        &elsewhere.join("zarr.json"),
        &dir.join("c/result.zarr/zarr.json"),
    );
    let outside_voxel = voxel_store(top.path(), "elsewhere-voxel", 3, 3);
    let inside_voxel = voxel_store(&dir, "v", 0, 3);
    std::fs::remove_file(inside_voxel.join("fields/c/0/zarr.json")).expect("the level");
    symlink(
        &outside_voxel.join("fields/c/0/zarr.json"),
        &inside_voxel.join("fields/c/0/zarr.json"),
    );
    let listed: Vec<_> = (serve::list_stores(&dir).into_iter())
        .map(|s| (s.path, s.written))
        .collect();
    assert_eq!(listed, [("a".to_string(), 1), ("v".to_string(), 0)]);
    for uri in [
        "/stores/b/result.zarr/zarr.json",
        "/stores/c/result.zarr/zarr.json",
        "/stores/v/result.zarr/fields/c/0/zarr.json",
    ] {
        let (status, _, _) = get(&router, uri, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let inside = serve::resolve_inside(&dir, "a/result.zarr/zarr.json").expect("inside");
    assert!(inside.ends_with("served/a/result.zarr/zarr.json"));
}

#[tokio::test]
async fn info_names_the_formats() {
    let dir = temp_dir();
    let (status, headers, body) = get(&router(dir.path()), "/api", &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(header(&headers, "content-type").starts_with("application/json"));
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["type"], "info");
    assert_eq!(value["format"], "serve-1");
    let ServeMessage::Info(info) = serde_json::from_value(value).expect("a serve-1 message") else {
        panic!("not an info");
    };
    assert!(info.formats.iter().any(|f| f == "result/4"));
    assert!(info.formats.iter().any(|f| f == "result/5"));
    assert!(info.runs);
    assert_eq!(info.max_runs, 1);
}

#[test]
fn a_public_bind_needs_a_token() {
    let dir = temp_dir();
    let served = dir.path().to_str().expect("a path of text");
    let args = ServeArgs::try_parse_from(["serve", served, "--bind", "0.0.0.0:8787"])
        .expect("the arguments parse");
    let error = args.config().expect_err("a public bind without a token");
    assert!(error.to_string().contains("--token"), "{error}");

    let args = ServeArgs::try_parse_from(["serve", served]).expect("the arguments parse");
    let config = args.config().expect("the loopback default");
    assert_eq!(config.bind.to_string(), "127.0.0.1:8787");
    assert_eq!(config.max_runs, 1);
    assert_eq!(config.token, None);

    let token = dir.path().join("token");
    write(&token, b"  s3cret\n");
    let args = ServeArgs::try_parse_from([
        "serve",
        served,
        "--bind",
        "0.0.0.0:8787",
        "--token",
        token.to_str().expect("a path of text"),
        "--cors",
        "https://a.example",
        "https://b.example",
    ])
    .expect("the arguments parse");
    let config = args.config().expect("a public bind with a token");
    assert_eq!(config.token.as_deref(), Some("s3cret"));
    assert_eq!(config.cors, ["https://a.example", "https://b.example"]);
}

/// A metadata document replaced in place by one of the same length within the same tick of the
/// clock, and a chunk replaced by a rename alike: their tags change, so the old tag gives the new
/// bytes and not a 304.
#[tokio::test]
async fn a_replaced_file_is_not_taken_for_the_old_one() {
    let dir = temp_dir();
    let store = fem_store(dir.path(), "a", 1, 3);
    let router = router(dir.path());

    let root = store.join("zarr.json");
    let chunk = store.join("fields/c/c/0/0");
    for (path, uri) in [
        (&root, "/stores/a/result.zarr/zarr.json"),
        (&chunk, "/stores/a/result.zarr/fields/c/c/0/0"),
    ] {
        let (_, headers, old_body) = get(&router, uri, &[]).await;
        let old_tag = header(&headers, "etag").to_string();
        let modified = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .expect("the modification time");
        let new_body: Vec<u8> = if path == &root {
            String::from_utf8(old_body.to_vec())
                .expect("text")
                .replace("\"written\":1", "\"written\":2")
                .into_bytes()
        } else {
            old_body.iter().map(|b| b ^ 1).collect()
        };
        assert_eq!(new_body.len(), old_body.len());
        assert_ne!(&new_body[..], &old_body[..]);
        if path == &root {
            // in place, the same inode
            std::fs::write(path, &new_body).expect("the new root");
        } else {
            // by a rename, as the writers replace a chunk
            let partial = path.with_extension("partial");
            std::fs::write(&partial, &new_body).expect("the new chunk");
            std::fs::rename(&partial, path).expect("the rename");
        }
        (std::fs::File::options().write(true).open(path))
            .and_then(|f| f.set_modified(modified))
            .expect("the old modification time");

        let (status, headers, body) = get(&router, uri, &[("if-none-match", &old_tag)]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(&body[..], &new_body[..], "{uri}");
        assert_ne!(header(&headers, "etag"), old_tag, "{uri}");
    }
}
