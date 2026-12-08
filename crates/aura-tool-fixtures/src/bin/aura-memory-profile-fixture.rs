//! Seed explicitly selected providers into an empty isolated acceptance profile.
use aura_config::{
    AuraPaths, ConfigModule, ConfigModuleBundleEntry, ModuleConfigValidator, SettingsFacade,
};
use aura_model_config::ModelConfigValidator;
use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fs,
    io::{self, Read},
    sync::Arc,
};
use url::Url;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let peer = fs::canonicalize(args.next().ok_or("missing isolated root")?)?;
    let temp = fs::canonicalize(env::temp_dir())?;
    if peer.parent() != Some(temp.as_path())
        || !peer
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("aura-dev-peer-"))
    {
        return Err("expected the isolated TEMP peer".into());
    }
    let scoped = |given: Option<String>| -> io::Result<_> {
        let path =
            fs::canonicalize(given.ok_or_else(|| io::Error::other("missing resolved location"))?)?;
        if path == peer || !path.starts_with(&peer) {
            return Err(io::Error::other("location is outside the isolated peer"));
        }
        Ok(path)
    };
    let config = scoped(args.next())?;
    let data = scoped(args.next())?;
    if args.next().is_some() || config == data {
        return Err("expected two separate Core locations".into());
    }
    let paths = AuraPaths::from_roots(config, data);
    import(&paths, io::stdin().lock())
}

fn import(paths: &AuraPaths, input: impl Read) -> Result<(), Box<dyn Error>> {
    let validator: Arc<dyn ModuleConfigValidator> = Arc::new(ModelConfigValidator);
    let facade = SettingsFacade::open_with_validators(
        paths.clone(),
        BTreeMap::from([(ConfigModule::Models, validator)]),
    )?;
    let snapshot = facade.snapshot(ConfigModule::Models)?;
    if snapshot
        .document
        .values
        .get("providers")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|p| !p.is_empty())
    {
        return Err("destination already has configured providers".into());
    }
    let mut bytes = Vec::new();
    input.take(512 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 512 * 1024 {
        return Err("isolated provider exceeds the size limit".into());
    }
    let values: BTreeMap<String, serde_json::Value> = serde_json::from_slice(&bytes)?;
    if !eligible_routes(&values) {
        return Err(
            "expected a single endpoint or an approved pair of official test endpoints".into()
        );
    }
    facade.commit_module_bundle(vec![ConfigModuleBundleEntry {
        module: ConfigModule::Models,
        expected_revision: snapshot.document.revision,
        replacement_values: Some(values),
    }])?;
    Ok(())
}

fn eligible_routes(values: &BTreeMap<String, serde_json::Value>) -> bool {
    let Some(providers) = values.get("providers").and_then(serde_json::Value::as_object) else {
        return false;
    };
    let Some(endpoints) = values.get("endpoints").and_then(serde_json::Value::as_object) else {
        return false;
    };
    if providers.len() == 1 && endpoints.len() == 1 {
        return true;
    }
    if providers.len() != 2 || endpoints.len() != 2 {
        return false;
    }
    let mut chat = false;
    let mut embedding = false;
    for entry in endpoints.values() {
        let Some(url) = entry
            .get("base_url")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| Url::parse(value).ok())
        else {
            return false;
        };
        if url.scheme() != "https"
            || url.port_or_known_default() != Some(443)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return false;
        }
        match url.host_str() {
            Some("api.deepseek.com") => chat = true,
            Some("api.openai.com" | "dashscope.aliyuncs.com") => embedding = true,
            _ => return false,
        }
    }
    chat && embedding
}

#[cfg(test)]
mod tests {
    use super::eligible_routes;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    fn registry(chat: &str, embedding: &str) -> BTreeMap<String, Value> {
        BTreeMap::from([
            ("providers".into(), json!({"chat": {}, "embedding": {}})),
            (
                "endpoints".into(),
                json!({
                    "chat": {"base_url": chat},
                    "embedding": {"base_url": embedding},
                }),
            ),
        ])
    }

    #[test]
    fn paired_fixture_requires_one_official_chat_and_one_official_embedding_endpoint() {
        let chat = "https://api.deepseek.com";
        for host in
            ["https://api.openai.com/v1", "https://dashscope.aliyuncs.com/compatible-mode/v1"]
        {
            assert!(eligible_routes(&registry(chat, host)));
        }
        for url in [
            "http://api.openai.com/v1",
            "https://api.openai.com:8317/v1",
            "https://api.openai.com.example.invalid/v1",
            "https://example.invalid/v1",
            chat,
        ] {
            assert!(!eligible_routes(&registry(chat, url)));
        }
    }
}
