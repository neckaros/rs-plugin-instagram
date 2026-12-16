//! Calls the built plugin (`cargo build --release --target wasm32-unknown-unknown` first).

use extism::{convert::Json, *};
use rs_plugin_common_interfaces::{
    lookup::{RsLookupMovie, RsLookupPerson, RsLookupQuery, RsLookupSourceResult, RsLookupWrapper},
    request::RsRequestPluginRequest,
    PluginCredential, RsLink, RsLinkType, RsRequest, RsRequestStatus,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PaginatedLookupSourceResult {
    result: RsLookupSourceResult,
    next_page_key: Option<String>,
}

/// The server's cache host functions (`docs/PLUGINS.md` of the server), in memory.
static CACHE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheSet {
    key: String,
    value: String,
}

host_fn!(rs_cache_get(_user_data: (); key: String) -> Json<Option<String>> {
    Ok(Json(CACHE.lock().unwrap().get(&key).cloned()))
});

host_fn!(rs_cache_set(_user_data: (); entry: Json<CacheSet>) {
    let Json(entry) = entry;
    CACHE.lock().unwrap().insert(entry.key, entry.value);
    Ok(())
});

host_fn!(rs_cache_remove(_user_data: (); key: String) {
    CACHE.lock().unwrap().remove(&key);
    Ok(())
});

fn build_plugin() -> Plugin {
    let wasm = Wasm::file("target/wasm32-unknown-unknown/release/rs_plugin_instagram.wasm");
    let manifest = Manifest::new([wasm]).with_allowed_host("*");
    let functions = [
        Function::new("rs_cache_get", [PTR], [PTR], UserData::new(()), rs_cache_get),
        Function::new("rs_cache_set", [PTR], [], UserData::new(()), rs_cache_set),
        Function::new("rs_cache_remove", [PTR], [], UserData::new(()), rs_cache_remove),
    ];
    Plugin::new(&manifest, functions, true).expect("Failed to create plugin")
}

/// The session cookie of the live logged-in tests: the file named by
/// `INSTAGRAM_SESSION_FILE` (its `sessionid` value, or the whole cookie string).
fn session() -> Option<PluginCredential> {
    let path = std::env::var("INSTAGRAM_SESSION_FILE").ok()?;
    let value = std::fs::read_to_string(path).ok()?.trim().to_string();
    Some(PluginCredential {
        password: Some(value),
        ..Default::default()
    })
}

fn lookup(query: RsLookupQuery) -> PaginatedLookupSourceResult {
    lookup_with(query, None).expect("lookup call failed")
}

fn lookup_with(
    query: RsLookupQuery,
    credential: Option<PluginCredential>,
) -> Result<PaginatedLookupSourceResult, Error> {
    let input = serde_json::to_string(&RsLookupWrapper {
        query,
        credential,
        params: None,
    })
    .unwrap();
    let mut plugin = build_plugin();
    let output = plugin.call::<&str, &[u8]>("lookup", &input)?;
    Ok(serde_json::from_slice(output).expect("Failed to parse lookup answer"))
}

fn person(socials: Option<Vec<RsLink>>) -> RsLookupQuery {
    RsLookupQuery::Person(RsLookupPerson {
        name: Some("Someone".into()),
        socials,
        ..Default::default()
    })
}

#[test]
fn infos_report_the_crate_version() {
    let mut plugin = build_plugin();
    let output = plugin.call::<&str, &[u8]>("infos", "").expect("infos call failed");
    let info: serde_json::Value = serde_json::from_slice(output).unwrap();
    assert_eq!(info["name"], "instagram");
    assert_eq!(
        info["version"],
        env!("CARGO_PKG_VERSION_MINOR").parse::<u16>().unwrap()
    );
    assert_eq!(info["capabilities"], serde_json::json!(["lookup", "request"]));
}

#[test]
fn only_a_person_with_an_instagram_link_applies() {
    let movie = lookup(RsLookupQuery::Movie(RsLookupMovie::default()));
    assert_eq!(movie.result, RsLookupSourceResult::NotApplicable);

    let no_link = lookup(person(None));
    assert_eq!(no_link.result, RsLookupSourceResult::NotApplicable);

    let other_link = lookup(person(Some(vec![RsLink {
        platform: "twitter".into(),
        id: "someone".into(),
        ..Default::default()
    }])));
    assert_eq!(other_link.result, RsLookupSourceResult::NotApplicable);
}

/// Live, logged out: Instagram may rate limit or ask to log in, so run it by
/// hand with `cargo test -- --ignored`.
#[test]
#[ignore]
fn lists_the_latest_posts_of_a_public_account() {
    let found = lookup(person(Some(vec![RsLink {
        platform: "instagram".into(),
        kind: Some(RsLinkType::Profile),
        id: "nasa".into(),
        ..Default::default()
    }])));
    let RsLookupSourceResult::Requests(requests) = found.result else {
        panic!("expected requests, got {:?}", found.result);
    };
    assert!(!requests.is_empty());
    assert_eq!(found.next_page_key, None, "logged out, there is no next page");
    for request in &requests {
        assert_eq!(request.status, RsRequestStatus::Unprocessed);
        assert!(request.url.starts_with("https://www.instagram.com/p/"), "{}", request.url);
        assert_eq!(request.origin_url.as_deref(), Some(request.url.as_str()));
        assert!(request.thumbnail.is_some());
    }
}

fn process(request: RsRequest) -> Result<RsRequest, Error> {
    process_with(request, None)
}

fn process_with(request: RsRequest, credential: Option<PluginCredential>) -> Result<RsRequest, Error> {
    let input = serde_json::to_string(&RsRequestPluginRequest {
        request,
        credential,
        params: None,
    })
    .unwrap();
    let mut plugin = build_plugin();
    let output = plugin.call::<&str, &[u8]>("process", &input)?;
    Ok(serde_json::from_slice(output).expect("Failed to parse process answer"))
}

#[test]
fn other_links_are_left_to_other_plugins() {
    let error = process(RsRequest {
        url: "https://www.youtube.com/watch?v=abc".into(),
        ..Default::default()
    })
    .expect_err("not an instagram post");
    assert!(error.to_string().contains("Not an Instagram post"), "{}", error);
}

/// Live, logged out: run by hand with `cargo test -- --ignored`.
#[test]
#[ignore]
fn resolves_a_listed_post_to_its_file() {
    let found = lookup(person(Some(vec![RsLink {
        platform: "instagram".into(),
        kind: Some(RsLinkType::Profile),
        id: "nasa".into(),
        ..Default::default()
    }])));
    let RsLookupSourceResult::Requests(requests) = found.result else {
        panic!("expected requests, got {:?}", found.result);
    };
    let resolved = process(requests[0].clone()).expect("resolved");
    assert!(
        matches!(resolved.status, RsRequestStatus::FinalPublic | RsRequestStatus::NeedFileSelection),
        "{:?}",
        resolved.status
    );
    assert!(resolved.created.is_some());
}

fn person_on(username: &str, page_key: Option<String>) -> RsLookupQuery {
    RsLookupQuery::Person(RsLookupPerson {
        name: Some("Someone".into()),
        socials: Some(vec![RsLink {
            platform: "instagram".into(),
            kind: Some(RsLinkType::Profile),
            id: username.into(),
            ..Default::default()
        }]),
        page_key,
        ..Default::default()
    })
}

/// Live, logged in: needs `INSTAGRAM_SESSION_FILE`, run by hand with
/// `cargo test --test lookup_test -- --ignored logged_in`.
#[test]
#[ignore]
fn logged_in_every_page_comes_from_the_posts_query() {
    let credential = session().expect("set INSTAGRAM_SESSION_FILE");
    let first = lookup_with(person_on("nasa", None), Some(credential.clone())).expect("first page");
    let RsLookupSourceResult::Requests(first_posts) = first.result else {
        panic!("expected requests, got {:?}", first.result);
    };
    assert_eq!(first_posts.len(), 12);
    let next = first.next_page_key.expect("a next page");

    let second =
        lookup_with(person_on("nasa", Some(next)), Some(credential.clone())).expect("second page");
    let RsLookupSourceResult::Requests(second_posts) = second.result else {
        panic!("expected requests, got {:?}", second.result);
    };
    assert!(!second_posts.is_empty());
    assert!(second_posts.iter().all(|p| !first_posts.iter().any(|f| f.url == p.url)), "new posts");
    for request in first_posts.iter().chain(&second_posts) {
        assert_eq!(request.status, RsRequestStatus::Unprocessed);
        assert!(request.url.starts_with("https://www.instagram.com/p/"), "{}", request.url);
        assert!(request.thumbnail.is_some(), "{}", request.url);
        assert!(request.created.is_some(), "{}", request.url);
    }

    let resolved = process_with(second_posts[0].clone(), Some(credential)).expect("resolved");
    assert!(
        matches!(resolved.status, RsRequestStatus::FinalPublic | RsRequestStatus::NeedFileSelection),
        "{:?}",
        resolved.status
    );
}
