use super::{
    fixtures::{Corpus, Topic, fixture},
    quality::{evaluate, evaluate_configured, print_quality},
};
use aura_config::{AuraPaths, SettingsFacade};
use aura_memory::canvas::CanvasProject;
use std::{collections::BTreeMap, fs, sync::Arc, time::Duration};

#[test]
fn n4_native_weight_and_one_hop_retention_gate() {
    for (name, split) in [("development.json", "development"), ("holdout.json", "holdout")] {
        let topics: Vec<Topic> =
            serde_json::from_slice(&fs::read(fixture(name)).expect("N4 corpus"))
                .expect("N4 topic fixtures");
        let corpus = Corpus::stage(&topics).expect("isolated corpus");
        let settings = Arc::new(
            SettingsFacade::open(AuraPaths::from_roots(
                corpus.temp.path().join("config"),
                corpus.temp.path().join("data"),
            ))
            .expect("isolated memory settings"),
        );
        corpus.memory.configure_native_association(&settings, || Some(BTreeMap::new()));
        let projects = corpus.projects.each_ref().map(|workspace| CanvasProject {
            id: workspace.workspace_id,
            name: workspace.workspace_id.to_string(),
            online: Some(workspace.clone()),
            epoch: 1,
        });
        for project in &projects {
            corpus.memory.canvas_view(Some(project.id), &projects).expect("request project graph");
        }
        corpus.memory.canvas_view(None, &projects).expect("request global graph");
        let mut settled = false;
        for _ in 0..160 {
            if !corpus.memory.advance_canvas().expect("build association fixture") {
                settled = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(settled, "fixture graph did not settle");
        let baseline = evaluate(&corpus, &topics, true).expect("current literal recall");
        print_quality(split, "literal-current", None, &baseline, None, true);
        for (name, weighted, associated) in [
            ("weighted", true, false),
            ("one-hop", false, true),
            ("weighted-and-one-hop", true, true),
        ] {
            let snapshot = settings.memory_settings();
            let mut edit = snapshot.settings;
            edit.native_association.weighted_recall = weighted;
            edit.native_association.associated_recall = associated;
            settings
                .update_memory_settings(snapshot.revision.unwrap_or(1), &edit)
                .expect("set evaluation policy");
            let value = evaluate_configured(&corpus, &topics, true, true)
                .expect("production native recall pipeline");
            print_quality(split, name, None, &value, None, true);
            println!(
                "n11_retention_gate {}",
                serde_json::json!({ "split": split, "variant": name, "qualifies_at_3": value.native_qualifies(&baseline) })
            );
        }
    }
}
