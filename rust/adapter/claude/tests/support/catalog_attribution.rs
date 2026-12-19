use crate::native::McpServer;

use super::*;

#[test]
fn provided_tools_are_in_every_session_catalog() {
    let provided = ToolDefinition {
        name: "Bash".into(),
        execution_owner: "user".into(),
        source: NATIVE_SOURCE.into(),
        ..ToolDefinition::default()
    };
    let mut catalog = Catalog {
        provided: vec![provided],
        ..Catalog::default()
    };
    let mut owners = |session: Option<SessionId>| {
        let listed = catalog.list(session).tools.into_iter();
        let owners: Vec<_> = listed
            .map(|tool| (tool.name, tool.execution_owner.to_string()))
            .collect();
        catalog.observe(&InitFrame {
            tools: Some(vec!["Bash".into()]),
            ..InitFrame::default()
        });
        owners
    };
    let own = vec![("Bash".to_owned(), "user".to_owned())];
    assert!(owners(None).is_empty());
    assert_eq!(owners(Some("session".into())), own);
    assert_eq!(catalog.attribution_for("mcp__oxap__Bash"), NATIVE_SOURCE);

    let mut fresh = Catalog {
        provided: catalog.provided.clone(),
        ..Catalog::default()
    };
    assert_eq!(fresh.list(Some("session".into())).tools[0].name, "Bash");
}

#[test]
fn refresh_preserves_attribution_from_the_last_scoped_list() {
    let mut catalog = Catalog::default();
    let native = "Bash";
    let mcp = "mcp__files__read";
    let init = InitFrame {
        tools: Some(vec![native.into(), mcp.into()]),
        mcp_servers: vec![McpServer {
            name: "files".into(),
            ..McpServer::default()
        }],
        ..InitFrame::default()
    };
    catalog.list(Some("session".into()));
    catalog.observe(&init);
    catalog.list(None);
    assert_eq!(catalog.attribution[native], NATIVE_SOURCE);
    assert!(!catalog.attribution.contains_key(mcp));

    catalog.observe(&InitFrame::default());
    assert!(catalog.attribution.is_empty());
    catalog.observe(&init);

    catalog.list(Some("session".into()));
    assert_eq!(catalog.attribution[mcp], "mcp:files");
    catalog.observe(&InitFrame {
        tools: Some(vec![mcp.into()]),
        ..InitFrame::default()
    });
    assert_eq!(catalog.attribution[native], NATIVE_SOURCE);
    assert_eq!(catalog.attribution[mcp], "mcp:files");

    catalog.list(Some("session".into()));
    assert!(!catalog.attribution.contains_key(native));
    assert_eq!(catalog.attribution[mcp], NATIVE_SOURCE);
}
