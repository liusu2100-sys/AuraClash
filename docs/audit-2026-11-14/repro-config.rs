use auraclash_lib::{aurasub, config, profiles, settings::Settings, system};
fn main() {
    let root = std::path::Path::new("/private/tmp/auraclash-audit-20261114/synthetic");
    std::fs::create_dir_all(root.join("profiles")).unwrap();
    std::fs::write(root.join("settings.json"), r#"{"secret":"SYNTHETIC_CONTROLLER_SECRET","webdav":{"password":"SYNTHETIC_WEBDAV_PASSWORD"}}"#).unwrap();
    std::fs::write(root.join("profiles.json"), r#"{"items":[{"url":"https://example.invalid/sub?token=SYNTHETIC_SUB_TOKEN"}]}"#).unwrap();
    std::fs::write(root.join("profiles/synthetic.yaml"), "proxies:\n  - {name: Test, type: trojan, server: example.invalid, port: 443, password: SYNTHETIC_NODE_PASSWORD}\n").unwrap();
    std::fs::write(root.join("account.token"), "SYNTHETIC_ACCOUNT_TOKEN").unwrap();
    let bytes = system::create_backup(root).unwrap();
    std::fs::write(root.join("backup.zip"), bytes).unwrap();
    let mut opts = aurasub::PipelineOptions::default();
    opts.exclude.clear();
    let nodes = aurasub::parse_subscription("proxies:\n - {name: AccountA, type: trojan, server: shared.invalid, port: 443, password: a}\n - {name: AccountB, type: trojan, server: shared.invalid, port: 443, password: b}\n").unwrap();
    let result = aurasub::run_pipeline(vec![(aurasub::Source::default(), Ok(nodes))], &opts);
    println!("dedupe: input=2, kept={}, dropped={}", result.report.total, result.report.duplicated);
    let profile = "proxies: []\nproxy-groups:\n - {name: synthetic-group, type: select, proxies: [DIRECT]}\nlisteners:\n - {name: synthetic-listener, type: mixed, listen: '0.0.0.0', port: 29992}\nrules: ['MATCH,synthetic-group']\n";
    let normalized = profiles::normalize_profile(profile).unwrap();
    let out = config::build_runtime(Some((&normalized, "synthetic")), &Settings::default()).unwrap();
    println!("runtime: allow-lan={:?}, additional-listeners={}", out.config.get("allow-lan").and_then(|v| v.as_bool()), out.config.get("listeners").and_then(|v| v.as_sequence()).map(|v| v.len()).unwrap_or(0));
}
