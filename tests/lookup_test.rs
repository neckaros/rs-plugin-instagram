//! Calls the built plugin (`cargo build --release --target wasm32-unknown-unknown` first).

use extism::*;
use rs_plugin_common_interfaces::{
    lookup::{RsLookupMovie, RsLookupPerson, RsLookupQuery, RsLookupSourceResult, RsLookupWrapper},
    request::RsRequestPluginRequest,
    RsLink, RsLinkType, RsRequest, RsRequestStatus,
};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PaginatedLookupSourceResult {
    result: RsLookupSourceResult,
    next_page_key: Option<String>,
}

fn build_plugin() -> Plugin {
    let wasm = Wasm::file("target/wasm32-unknown-unknown/release/rs_plugin_instagram.wasm");
    let manifest = Manifest::new([wasm]).with_allowed_host("*");
    Plugin::new(&manifest, [], true).expect("Failed to create plugin")
}

fn lookup(query: RsLookupQuery) -> PaginatedLookupSourceResult {
    let input = serde_json::to_string(&RsLookupWrapper {
        query,
        credential: None,
        params: None,
    })
    .unwrap();
    let mut plugin = build_plugin();
    let output = plugin
        .call::<&str, &[u8]>("lookup", &input)
        .expect("lookup call failed");
    serde_json::from_slice(output).expect("Failed to parse lookup answer")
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
        assert!(request.thumbnail_url.is_some());
    }
}

fn process(request: RsRequest) -> Result<RsRequest, Error> {
    let input = serde_json::to_string(&RsRequestPluginRequest {
        request,
        credential: None,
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
