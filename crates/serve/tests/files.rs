//! The stores of a directory over HTTP: their list, their files with ranges and caching, and the
//! refusal of paths out of the directory.
mod common;

use axum::http::StatusCode;
use clap::Parser;
use common::{
    GEOMETRY_CHUNK, GEOMETRY_KEY, entry, fem_started, fem_store, geometry_store, get, header,
    router, set_voxel_attribute, temp_dir, voxel_started, voxel_store, write,
};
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
            ("a", "result/4", 2, 3, StoreState::Running),
            ("b/c", "result/5", 2, 2, StoreState::Done),
        ]
    );

    let (status, _, body) = get(&router(dir.path()), "/api/stores", &[]).await;
    assert_eq!(status, StatusCode::OK);
    let message = common::message(&body);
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

/// The `Cache-Control` of a file that never changes again.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

#[tokio::test]
async fn final_files_are_immutable_and_others_revalidate() {
    let dir = temp_dir();
    let fem = fem_store(dir.path(), "fem", 2, 4);
    // the next output time being written: its chunk exists, `written` does not count it yet
    write(&fem.join("fields/c/c/2/0"), b"half");
    let voxel = voxel_store(dir.path(), "voxel", 2, 4);
    write(&voxel.join("fields/c/0/c/2/0/0/0"), b"half");
    let router = router(dir.path());

    // under the store's generation; under `/stores/` every file revalidates
    let cases = [
        ("fem", "fields/c/c/1/0", IMMUTABLE),
        ("fem", "zarr.json", "no-cache"),
        ("fem", "extents/fields/c/c/0/0", "no-cache"),
        ("fem", "fields/c/c/2/0", "no-cache"),
        ("voxel", "fields/c/0/c/1/0/0/0", IMMUTABLE),
        ("voxel", "zarr.json", "no-cache"),
        ("voxel", "fields/c/0/zarr.json", "no-cache"),
        ("voxel", "fields/c/0/c/2/0/0/0", "no-cache"),
    ];
    for (store, key, cache) in cases {
        let href = entry(dir.path(), store).href;
        for (uri, cache) in [
            (format!("/{href}/{key}"), cache),
            (format!("/stores/{store}/result.zarr/{key}"), "no-cache"),
        ] {
            let (status, headers, _) = get(&router, &uri, &[]).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert_eq!(header(&headers, "cache-control"), cache, "{uri}");
            header(&headers, "last-modified");
            let etag = header(&headers, "etag").to_string();
            assert!(etag.starts_with('"') && etag.ends_with('"'), "{etag}");

            let (status, headers, body) = get(&router, &uri, &[("if-none-match", &etag)]).await;
            assert_eq!(status, StatusCode::NOT_MODIFIED, "{uri}");
            assert_eq!(header(&headers, "etag"), etag, "{uri}");
            assert!(body.is_empty(), "{uri}");
        }
    }
}

/// A result/5 store written since the writer keeps `written` in its root: the root's count is
/// taken, not the one the ranges give (here an image all NaN at the second time, its range null).
#[test]
fn the_root_written_is_preferred() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "v", 1, 3);
    set_voxel_attribute(&store, "written", serde_json::json!(2));
    let listed = entry(dir.path(), "v");
    assert_eq!((listed.written, listed.times), (2, 3));
    assert_eq!(listed.state, StoreState::Running);
    set_voxel_attribute(&store, "written", serde_json::json!(3));
    assert_eq!(entry(dir.path(), "v").state, StoreState::Done);
}

/// A result/5 store written before the writer kept `written`: it is derived from the ranges.
#[test]
fn an_older_voxel_store_still_derives_written() {
    let dir = temp_dir();
    voxel_store(dir.path(), "v", 1, 3);
    let listed = entry(dir.path(), "v");
    assert_eq!((listed.written, listed.times), (1, 3));
}

/// The first 12 hex digits of the SHA-256 of `text`.
fn generation_of(text: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(text.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    hex[..12].to_string()
}

/// The inode of the directory `path`.
fn inode(path: &std::path::Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).expect("the directory").ino()
}

#[tokio::test]
async fn final_keys_are_immutable_only_under_their_generation() {
    let dir = temp_dir();
    let voxel = voxel_store(dir.path(), "runs/v", 2, 3);
    set_voxel_attribute(&voxel, "written", serde_json::json!(2));
    voxel_started(&voxel, "2026-12-17T10:00:00Z");
    let fem = fem_store(dir.path(), "f", 2, 3);
    fem_started(&fem, "2026-12-17T09:00:00Z");
    let unstarted = voxel_store(dir.path(), "u", 1, 1);
    let router = router(dir.path());

    // the generation: of the format, the run's start and the inode of `result.zarr`
    for (path, store, text) in [
        ("runs/v", &voxel, "result/5\n2026-12-17T10:00:00Z\n"),
        ("f", &fem, "result/4\n2026-12-17T09:00:00Z\n"),
        ("u", &unstarted, "result/5\n\n"),
    ] {
        let listed = entry(dir.path(), path);
        let generation = generation_of(&format!("{text}{}", inode(store)));
        assert_eq!(listed.generation, generation, "{path}");
        assert_eq!(
            listed.href,
            format!("g/{generation}/stores/{path}/result.zarr")
        );
    }

    let cases = [
        ("runs/v", "fields/c/0/c/1/0/0/0"),
        ("f", "fields/c/c/1/0"),
        ("u", "fields/c/0/c/0/0/0/0"),
    ];
    for (path, key) in cases {
        let href = entry(dir.path(), path).href;
        let (status, headers, body) = get(&router, &format!("/{href}/{key}"), &[]).await;
        assert_eq!(status, StatusCode::OK, "{href}/{key}");
        assert_eq!(header(&headers, "cache-control"), IMMUTABLE, "{href}/{key}");
        let uri = format!("/stores/{path}/result.zarr/{key}");
        let (status, headers, plain) = get(&router, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(header(&headers, "cache-control"), "no-cache", "{uri}");
        assert_eq!(body, plain, "{uri}");
    }
}

#[tokio::test]
async fn a_replaced_store_answers_gone() {
    let dir = temp_dir();
    let make = |started: &str| {
        let voxel = voxel_store(dir.path(), "v", 2, 2);
        set_voxel_attribute(&voxel, "written", serde_json::json!(2));
        voxel_started(&voxel, started);
        let fem = fem_store(dir.path(), "f", 1, 1);
        fem_started(&fem, started);
    };
    make("2026-12-17T10:00:00Z");
    let router = router(dir.path());
    let keys = [("v", "fields/c/0/c/1/0/0/0"), ("f", "fields/c/c/0/0")];
    let old: Vec<_> = keys
        .iter()
        .map(|(path, _)| entry(dir.path(), path))
        .collect();
    for ((_, key), old) in keys.iter().zip(&old) {
        let (status, _, _) = get(&router, &format!("/{}/{key}", old.href), &[]).await;
        assert_eq!(status, StatusCode::OK, "{}", old.href);
    }

    // a run into the same directory: the store removed whole and made again
    for (path, _) in keys {
        std::fs::remove_dir_all(dir.path().join(path).join("result.zarr")).expect("the store");
    }
    make("2026-12-17T11:00:00Z");
    for ((path, key), old) in keys.iter().zip(&old) {
        let new = entry(dir.path(), path);
        assert_ne!(new.generation, old.generation, "{path}");
        assert_ne!(new.href, old.href, "{path}");
        for name in [key, &"zarr.json"] {
            let uri = format!("/{}/{name}", old.href);
            let (status, headers, body) = get(&router, &uri, &[]).await;
            assert_eq!(status, StatusCode::GONE, "{uri}");
            assert!(header(&headers, "content-type").starts_with("application/json"));
            let ServeMessage::Error { message } = common::message(&body) else {
                panic!("{uri}: not an error");
            };
            assert!(message.contains(&format!("'{path}'")), "{message}");
            assert!(message.contains(&new.generation), "{message}");
        }
        let (status, _, _) = get(&router, &format!("/{}/{key}", new.href), &[]).await;
        assert_eq!(status, StatusCode::OK, "{}", new.href);
    }

    // no store at the path: not found
    let gone = format!("/g/{}/stores/none/result.zarr/zarr.json", old[0].generation);
    let (status, _, _) = get(&router, &gone, &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// With `written` in the root, the lumen concentrations of the output times below it are final:
/// the writer raises it after the last lumen of a time. Not so in a store without it, nor for the
/// vessel pieces, which have no time.
#[tokio::test]
async fn vessel_chunks_below_written_are_final() {
    let dir = temp_dir();
    let recorded = voxel_store(dir.path(), "v", 2, 3);
    set_voxel_attribute(&recorded, "written", serde_json::json!(2));
    let older = voxel_store(dir.path(), "w", 2, 3);
    for store in [&recorded, &older] {
        for key in [
            "vessels/c/c/0/0",
            "vessels/c/c/1/0",
            "vessels/c/c/2/0",
            "vessels/start/c/0/0",
        ] {
            write(&store.join(key), b"vessels");
        }
    }
    let router = router(dir.path());
    let cases = [
        ("v", "vessels/c/c/0/0", IMMUTABLE),
        ("v", "vessels/c/c/1/0", IMMUTABLE),
        ("v", "vessels/c/c/2/0", "no-cache"),
        ("v", "vessels/start/c/0/0", "no-cache"),
        ("w", "vessels/c/c/0/0", "no-cache"),
        ("w", "vessels/start/c/0/0", "no-cache"),
    ];
    for (path, key, cache) in cases {
        let uri = format!("/{}/{key}", entry(dir.path(), path).href);
        let (status, headers, _) = get(&router, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(header(&headers, "cache-control"), cache, "{uri}");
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
        "/g/000000000000/stores/../secret.txt",
        "/g/000000000000/stores/%2e%2e/secret.txt",
        "/g/000000000000/stores/a/result.zarr/%2e%2e%2f%2e%2e%2f%2e%2e%2fsecret.txt",
        "/g/../stores/a/result.zarr/zarr.json",
        "/g/%2e%2e/stores/a/result.zarr/zarr.json",
        format!("/{}/link", entry(&dir, "a").href).as_str(),
        format!("/{}/../../../secret.txt", entry(&dir, "a").href).as_str(),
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
    let ServeMessage::Info(info) = common::message(&body) else {
        panic!("not an info");
    };
    assert_eq!(info.formats, ["result/4", "result/5", "geometry/1"]);
    assert!(info.runs);
    assert_eq!(info.max_runs, 1);
}

/// Every server has a token: one of its own, made at the start, where no file gives one. Only a
/// loopback address may go without (`--no-token`).
#[test]
fn a_server_has_a_token_unless_it_is_local_and_told_not_to() {
    let dir = temp_dir();
    let served = dir.path().to_str().expect("a path of text");
    let config = |args: &[&str]| {
        let mut all = vec!["serve", served];
        all.extend_from_slice(args);
        ServeArgs::try_parse_from(all)
            .expect("the arguments parse")
            .config()
    };
    let made = config(&[]).expect("the loopback default");
    assert_eq!(made.bind.to_string(), "127.0.0.1:8787");
    assert_eq!(made.max_runs, 1);
    let token = made.token.clone().expect("a token made");
    assert_eq!(token.len(), 64, "{token}");
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()), "{token}");
    assert!(made.announce_token);
    let again = config(&[]).expect("the loopback default");
    assert_ne!(again.token, made.token, "a token per start");

    let public = config(&["--bind", "0.0.0.0:8787"]).expect("a public bind, its token made");
    assert_eq!(public.token.map(|t| t.len()), Some(64));

    let open = config(&["--no-token"]).expect("a loopback bind without a token");
    assert_eq!((open.token, open.announce_token), (None, false));
    let open = config(&["--no-token", "--bind", "[::1]:0"]).expect("the IPv6 loopback");
    assert_eq!(open.token, None);
    let error = config(&["--no-token", "--bind", "0.0.0.0:8787"]).expect_err("a public bind");
    assert!(error.to_string().contains("--no-token"), "{error}");

    let file = dir.path().join("token");
    write(&file, b"  s3cret\n");
    let given = config(&[
        "--bind",
        "0.0.0.0:8787",
        "--token",
        file.to_str().expect("a path of text"),
        "--cors",
        "https://a.example",
        "https://b.example",
    ])
    .expect("a public bind with a token");
    assert_eq!(given.token.as_deref(), Some("s3cret"));
    assert!(!given.announce_token, "a token of a file is not printed");
    assert_eq!(given.cors, ["https://a.example", "https://b.example"]);
    let file = file.to_str().expect("a path of text");
    assert!(
        ServeArgs::try_parse_from(["serve", served, "--no-token", "--token", file]).is_err(),
        "--no-token with --token"
    );

    // Studio's link printed at the start: the address the browser reaches, the token in its
    // fragment.
    let studio = "https://matthiaskoenig.github.io/voxstrata-studio/";
    for (addr, token, url) in [
        ("127.0.0.1:8787", None, "?server=http://127.0.0.1:8787/"),
        (
            "0.0.0.0:41000",
            Some("ab12"),
            "?server=http://127.0.0.1:41000/#token=ab12",
        ),
        ("[::]:8787", None, "?server=http://[::1]:8787/"),
        (
            "[::1]:8787",
            Some("x"),
            "?server=http://[::1]:8787/#token=x",
        ),
        ("192.168.1.2:8787", None, "?server=http://192.168.1.2:8787/"),
    ] {
        let addr = addr.parse().expect("an address");
        assert_eq!(serve::studio_url(addr, token), format!("{studio}{url}"));
    }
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

/// A store short of its output times is `running` (whoever writes it: the server reports runs it
/// did not start), `failed` only where its own record says its run ended, and `done` once every
/// output time is written.
#[test]
fn the_state_of_a_store_is_that_of_its_own_record() {
    let dir = temp_dir();
    // result/5: the root's written, and the end of the run in its record.
    let store = voxel_store(dir.path(), "v", 1, 3);
    set_voxel_attribute(&store, "written", serde_json::json!(1));
    assert_eq!(entry(dir.path(), "v").state, StoreState::Running);
    voxel_started(&store, "2026-12-17T10:00:00Z");
    assert_eq!(entry(dir.path(), "v").state, StoreState::Running);
    let run = serde_json::json!({"run": {
        "started_utc": "2026-12-17T10:00:00Z",
        "ended_utc": "2026-12-17T10:05:00Z",
    }});
    set_voxel_attribute(&store, "provenance", run);
    assert_eq!(entry(dir.path(), "v").state, StoreState::Failed);
    set_voxel_attribute(&store, "written", serde_json::json!(3));
    assert_eq!(entry(dir.path(), "v").state, StoreState::Done);
    // result/4: `finished` in the group `run`.
    let store = fem_store(dir.path(), "f", 1, 3);
    assert_eq!(entry(dir.path(), "f").state, StoreState::Running);
    fem_started(&store, "2026-12-17T10:00:00Z");
    assert_eq!(entry(dir.path(), "f").state, StoreState::Running);
    let run = serde_json::json!({"zarr_format": 3, "node_type": "group", "attributes": {
        "started": "2026-12-17T10:00:00Z",
        "finished": "2026-12-17T10:05:00Z",
    }});
    write(&store.join("run/zarr.json"), run.to_string().as_bytes());
    assert_eq!(entry(dir.path(), "f").state, StoreState::Failed);
    fem_store(dir.path(), "g", 3, 3);
    assert_eq!(entry(dir.path(), "g").state, StoreState::Done);
}

/// The written output times of a result/5 store without `written` in its root are those of its
/// images' coarsest levels, which the writer finishes last: a time whose finer level has its
/// range while the coarse one is being written is not written yet.
#[test]
fn a_derived_written_is_that_of_the_coarsest_level() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "v", 2, 3);
    let level = serde_json::json!({
        "zarr_format": 3,
        "node_type": "array",
        "attributes": {"range": [[0.0, 1.0], null, null]},
    });
    write(
        &store.join("fields/c/1/zarr.json"),
        level.to_string().as_bytes(),
    );
    assert_eq!(entry(dir.path(), "v").written, 1);
    let level = serde_json::json!({
        "zarr_format": 3,
        "node_type": "array",
        "attributes": {"range": [[0.0, 1.0], [0.0, 1.0], null]},
    });
    write(
        &store.join("fields/c/1/zarr.json"),
        level.to_string().as_bytes(),
    );
    assert_eq!(entry(dir.path(), "v").written, 2);
}

#[tokio::test]
async fn a_file_of_a_geometry_store_is_immutable_under_its_generation() {
    let dir = temp_dir();
    let store = geometry_store(dir.path(), "cube/geometry.zarr");
    let router = router(dir.path());
    let href = entry(dir.path(), "cube/geometry.zarr").href;
    let root = std::fs::read(store.join("zarr.json")).expect("the root");
    for (key, bytes) in [
        ("zarr.json", root.as_slice()),
        (GEOMETRY_KEY, GEOMETRY_CHUNK),
    ] {
        let uri = format!("/{href}/{key}");
        let (status, headers, body) = get(&router, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(header(&headers, "cache-control"), IMMUTABLE, "{uri}");
        assert_eq!(body, bytes, "{uri}");
    }
}

#[tokio::test]
async fn a_file_of_a_geometry_store_under_stores_is_no_cache() {
    let dir = temp_dir();
    geometry_store(dir.path(), "cube/geometry.zarr");
    let router = router(dir.path());
    for uri in [
        "/stores/cube/geometry.zarr/zarr.json".to_owned(),
        format!("/stores/cube/geometry.zarr/{GEOMETRY_KEY}"),
    ] {
        let (status, headers, _) = get(&router, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(header(&headers, "cache-control"), "no-cache", "{uri}");
    }
}

#[tokio::test]
async fn a_geometry_store_made_again_answers_gone_under_its_old_generation() {
    let dir = temp_dir();
    let path = "cube/geometry.zarr";
    geometry_store(dir.path(), path);
    let router = router(dir.path());
    let old = entry(dir.path(), path);
    // Imported again later: the same bytes, and most often the inode of the directory removed
    // (the clock of the file times ticks every few ms).
    std::fs::remove_dir_all(dir.path().join(path)).expect("the store");
    std::thread::sleep(std::time::Duration::from_millis(20));
    geometry_store(dir.path(), path);
    let new = entry(dir.path(), path);
    assert_ne!(new.generation, old.generation);
    let uri = format!("/{}/zarr.json", old.href);
    let (status, _, body) = get(&router, &uri, &[]).await;
    assert_eq!(status, StatusCode::GONE, "{uri}");
    let ServeMessage::Error { message } = common::message(&body) else {
        panic!("{uri}: not an error");
    };
    assert!(message.contains(&format!("'{path}'")), "{message}");
    assert!(message.contains(&new.generation), "{message}");
    let (status, _, _) = get(&router, &format!("/{}/zarr.json", new.href), &[]).await;
    assert_eq!(status, StatusCode::OK, "{}", new.href);
}

#[tokio::test]
async fn a_geometry_store_with_a_name_to_encode_is_served() {
    let dir = temp_dir();
    geometry_store(dir.path(), "a b.geometry.zarr");
    let router = router(dir.path());
    let listed = entry(dir.path(), "a b.geometry.zarr");
    assert_eq!(
        listed.href,
        format!("g/{}/stores/a%20b.geometry.zarr", listed.generation)
    );
    let (status, headers, _) = get(&router, &format!("/{}/zarr.json", listed.href), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, "cache-control"), IMMUTABLE);
}

#[tokio::test]
async fn a_store_never_listed_is_never_served() {
    let dir = temp_dir();
    geometry_store(dir.path(), "real/m.geometry.zarr");
    std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).expect("the link");
    // named as a geometry store: of another format, without a root
    let other = geometry_store(dir.path(), "x/geometry.zarr");
    let root = std::fs::read_to_string(other.join("zarr.json")).expect("the root");
    write(
        &other.join("zarr.json"),
        root.replace("geometry/1", "geometry/9").as_bytes(),
    );
    write(
        &dir.path().join(format!("y/geometry.zarr/{GEOMETRY_KEY}")),
        GEOMETRY_CHUNK,
    );
    let router = router(dir.path());
    let listed: Vec<_> = (serve::list_stores(dir.path()).into_iter())
        .map(|s| s.path)
        .collect();
    assert_eq!(listed, ["real/m.geometry.zarr"]);
    let (status, _, _) = get(
        &router,
        &format!("/stores/real/m.geometry.zarr/{GEOMETRY_KEY}"),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for store in ["link/m.geometry.zarr", "x/geometry.zarr", "y/geometry.zarr"] {
        for uri in [
            format!("/stores/{store}/{GEOMETRY_KEY}"),
            format!("/stores/{store}/zarr.json"),
        ] {
            let (status, _, _) = get(&router, &uri, &[]).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        }
    }
}

/// Requests one after another on a kept-alive connection, as a browser sends them, are each
/// answered at once: a file's answer is written as its head and then its bytes, and where the
/// socket keeps Nagle's algorithm (no `TCP_NODELAY`) the bytes wait for the client's delayed
/// acknowledgement of the head, 40 ms on Linux, a stall in every request.
#[tokio::test]
async fn kept_alive_connections_answer_without_a_stall() {
    let dir = temp_dir();
    geometry_store(dir.path(), "cube/geometry.zarr");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a socket");
    let address = listener.local_addr().expect("its address");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let mut config = common::config(dir.path());
    config.max_runs = 0;
    let server = tokio::spawn(serve::serve_on(listener, config, async {
        stopped.await.ok();
    }));
    // one connection, kept alive between the requests
    let client = reqwest::Client::builder()
        .pool_max_idle_per_host(1)
        .build()
        .expect("a client");
    let url = format!("http://{address}/stores/cube/geometry.zarr/{GEOMETRY_KEY}");
    let mut times = Vec::new();
    for _ in 0..31 {
        let start = std::time::Instant::now();
        let response = (client.get(&url).header("range", "bytes=1-3").send())
            .await
            .expect("an answer");
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let bytes = response.bytes().await.expect("the bytes");
        assert_eq!(&bytes[..], &GEOMETRY_CHUNK[1..4]);
        times.push(start.elapsed());
    }
    times.sort();
    let median = times[times.len() / 2];
    assert!(
        median < std::time::Duration::from_millis(20),
        "a request takes {median:?} (median), the stall of a delayed acknowledgement"
    );
    stop.send(()).expect("the server");
    server.await.expect("the task").expect("the server");
}
