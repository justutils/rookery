mod support;

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair};
use reqwest::Method;
use serde_json::{Value, json};
use support::TestServer;

const PATH: &str = "/api/settings/authority";

#[tokio::test]
async fn authority_is_kept_and_removed() {
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(DnType::CommonName, "Example authority");
    let key = KeyPair::generate().unwrap();
    let text = params.self_signed(&key).unwrap().pem();

    let server = TestServer::start().await;
    let admin = server.set_up().await;
    assert_eq!(admin.get(PATH).await, (200, Value::Null));
    let with_key = json!({ "text": format!("{text}{}", key.serialize_pem()) });
    let (status, body) = admin.send(Method::PUT, PATH, with_key).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("authority_key"))
    );
    assert_eq!(admin.get(PATH).await.1, Value::Null);
    let noise = json!({ "text": format!("a note\n{text}") });
    let (status, saved) = admin.send(Method::PUT, PATH, noise).await;
    assert_eq!((status, &saved["name"]), (200, &json!("Example authority")));

    let cookie = admin.cookie.clone();
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    assert_eq!(admin.get(PATH).await, (200, saved));
    // The other choices do not touch it.
    let choices = json!({ "node_off": "never" });
    assert_eq!(
        admin.send(Method::PUT, "/api/settings", choices).await.0,
        200
    );
    assert_ne!(admin.get(PATH).await.1, Value::Null);
    assert_eq!(admin.send(Method::DELETE, PATH, Value::Null).await.0, 204);
    assert_eq!(admin.get(PATH).await.1, Value::Null);
    let anonymous = server.http.get(server.url(PATH)).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
}
