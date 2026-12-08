use super::*;

#[tokio::test]
async fn release_asset_redirects_only_to_listed_https_hosts_within_the_hop_limit() {
    let endpoint = target(true, vec![Reply::ok()]).await;
    let final_url =
        format!("{}?token=loopback-grant", endpoint.url("https", "redirect-target.test"));
    let initial = |reply| target(true, vec![reply]);
    let gateway =
        gateway(&[("redirect-target.test", &["127.0.0.1"]), ("proxy-target.test", &["127.0.0.1"])]);
    let allowed = vec!["redirect-target.test".to_owned()];
    let start = initial(Reply::redirect(final_url.clone())).await;
    let response = gateway
        .stream_release_asset(start.url("https", "proxy-target.test"), 128, None, true, &allowed)
        .await
        .expect("list admitted the loopback CDN");
    assert_eq!(response.status, 200);
    assert_eq!(
        (response.final_origin.host.as_str(), response.redirect_hops),
        ("redirect-target.test", 1)
    );
    let delivered = endpoint.requests.lock().expect("captured requests").clone();
    assert_eq!(delivered.len(), 1);
    let headers = String::from_utf8_lossy(&delivered[0]).to_ascii_lowercase();
    assert!(!headers.contains("authorization:") && !headers.contains("cookie:"));
    assert!(headers.starts_with("get /resource?token=loopback-grant http/"));
    assert!(headers.ends_with("\r\n\r\n"));

    for (location, hosts) in [
        (final_url.clone(), Vec::new()),
        (final_url.clone(), vec!["other-cdn.test".to_owned()]),
        (endpoint.url("http", "redirect-target.test"), allowed),
    ] {
        let start = initial(Reply::redirect(location)).await;
        let result = gateway
            .stream_release_asset(start.url("https", "proxy-target.test"), 128, None, true, &hosts)
            .await;
        assert!(matches!(result, Err(NetworkControlError::RedirectBlocked)));
    }
    assert_eq!(endpoint.requests.lock().expect("captured requests").len(), 1);

    let looping = target(true, vec![Reply::redirect("/resource".into())]).await;
    let result = gateway
        .stream_release_asset(
            looping.url("https", "proxy-target.test"),
            128,
            None,
            true,
            &["proxy-target.test".into()],
        )
        .await;
    assert!(matches!(result, Err(NetworkControlError::RedirectLimitExceeded)));
    assert_eq!(looping.requests.lock().expect("captured requests").len(), 6);
}
