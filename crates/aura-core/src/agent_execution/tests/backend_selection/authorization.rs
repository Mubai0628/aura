use super::support::*;
use super::*;
use aura_execution_orchestrator::DispatchStore;
use aura_security_contract::{
    ApprovalDecisionKind, ApprovalState, AuthorizationApproval, AuthorizationGrant,
    AuthorizationLifetime, AuthorizationScope, BackendRequirement, SecurityProfile,
};

#[tokio::test]
async fn readonly_network_shell_asks_for_missing_slices_without_attempt() {
    let (f, context) = case(PermissionMode::ReadOnly, "shell.cmd", true).await;
    let compat = descriptor(&f).await;
    let mut legacy = legacy_restricted(&compat);
    legacy.readiness =
        BackendReadiness::RepairRequired { reason: "runner.core_binding_mismatch.file_id".into() };
    match select(&f, &context, vec![candidate(legacy), candidate(compat)], None).await {
        Ok(Selection::ApprovalRequired { proposal, backend }) => {
            assert_eq!(backend.id.0, aura_backend_windows_user::compat::COMPAT_BACKEND_ID);
            assert_eq!(
                proposal.requested_capabilities,
                Some(vec![ResolvedCapability::ProcessExecute, ResolvedCapability::OrdinaryNetwork])
            );
        }
        other => panic!("the missing slices must be asked on compat: {other:?}"),
    }
    let store = f.service().broker.lock().expect("read the admitted ledger");
    assert!(
        aura_persistence_v2::tool::execution::call(
            store.database.connection(),
            context.validated.call.tool_call_id
        )
        .expect("admitted call")
        .attempt_id
        .is_none()
    );
}

fn running_grants(
    f: &Fixture,
    approved: &CallContext,
    later: &CallContext,
    decision: ApprovalDecisionKind,
) -> Vec<AuthorizationGrant> {
    let runtime = f.service().agent_execution_required().runtime;
    let at = approved.snapshot.created_at;
    let approval = AuthorizationApproval {
        approval_id: aura_domain_common::ApprovalRequestId::new(),
        revision: Revision::INITIAL,
        scope: AuthorizationScope {
            operation_fingerprint: approved.operation.fingerprint.clone(),
            profile: SecurityProfile::for_permission_mode(approved.snapshot.mode),
            backend_requirement: BackendRequirement {
                allowed_classes: [BackendClass::Native].into(),
                guarantees: Default::default(),
            },
            lifetime: AuthorizationLifetime::Once { operation_id: approved.operation.operation_id },
            consent: None,
            network_consent: None,
            memory_consent: None,
            mcp_consent: None,
            chrome_consent: None,
            chrome_site_consent: None,
            desktop_app_consent: None,
            file_consent: None,
            capability_limit: Some(vec![ResolvedCapability::ProcessExecute]),
        },
        allowed_decisions: vec![decision, ApprovalDecisionKind::Deny],
        state: ApprovalState::Pending,
        requested_at: at,
        expires_at: UtcTimestamp::from_value(at.value() + time::Duration::minutes(10)),
    };
    let mut store = f.service().broker.lock().expect("approval store");
    store
        .database
        .unit_of_work(|tx| {
            aura_persistence_v2::security::insert_approval(tx, &approval)?;
            aura_persistence_v2::security_approval::resolve(
                tx,
                approval.approval_id,
                Revision::INITIAL,
                &approved.operation,
                decision,
                BackendClass::Native,
                approved.snapshot.session_permission_revision,
                runtime,
                None,
                at,
            )
        })
        .expect("resolve the real approval")
        .expect("mint the explicit grant");
    aura_persistence_v2::security::grants_for_call(
        store.database.connection(),
        &later.operation.fingerprint,
        later.operation.content.identity.session_id,
    )
    .expect("offer the recorded consent to the later call")
}

#[tokio::test]
async fn expired_queue_decision_uses_only_the_remaining_one_time_grant() {
    // After six minutes the decision has elapsed but the grant is still
    // live. After eleven minutes neither may be used.
    for age in [6, 11] {
        let (f, mut call) = case(PermissionMode::ReadOnly, "shell.cmd", false).await;
        let now = UtcTimestamp::now();
        let at = UtcTimestamp::from_value(now.value() - time::Duration::minutes(age));
        call.snapshot.created_at = at;
        let grants = running_grants(&f, &call, &call, ApprovalDecisionKind::AllowOnce);
        let service = f.service().agent_execution_required();
        let backend = descriptor(&f).await;
        let mut policy = call.policy(at, service.runtime);
        policy.grants = &grants;
        let PolicyAuthorization::Allow { authorization } =
            aura_permission_engine::policy::authorize(&policy, &backend, None)
        else {
            panic!("initial one-time consent")
        };
        assert!(authorization.expires_at < now);
        let (_cancel, receiver) = tokio::sync::watch::channel(false);
        let store = aura_agent_execution::agent_execution::TestReservation {
            service,
            call,
            cancel: receiver,
        };
        let fresh = store
            .recheck_after_wait(&authorization, &backend)
            .expect("queue exceeded decision lifetime")
            .await;
        if age == 11 {
            assert!(fresh.is_err(), "an expired grant cannot be renewed");
            continue;
        }
        let fresh = fresh.expect("one-time consent is still live");
        assert_eq!(fresh.scope, authorization.scope);
        assert_eq!(fresh.basis, authorization.basis);
        assert!(fresh.expires_at > now);
        assert_eq!(Some(fresh.expires_at), grants[0].expires_at);
    }
}

#[tokio::test]
async fn expired_queue_decision_rechecks_the_original_shell_consent_and_honors_revocation() {
    let f = Fixture::with_exposure(PermissionMode::ReadOnly, &["shell.cmd"]).await;
    let args = |script| json!({"script":script,"requires_network":false,"working_directory":".","stdin":"","timeout_ms":1000,"max_output_bytes":4096});
    let batch =
        f.admit(&[("shell.cmd", args("echo approved")), ("shell.cmd", args("echo waiting"))]);
    let approved = &batch.calls[&batch.batch.calls[0].tool_call_id];
    let waiting = &batch.calls[&batch.batch.calls[1].tool_call_id];
    let grants = running_grants(&f, approved, waiting, ApprovalDecisionKind::AllowSession);
    let grant = grants.iter().find(|grant| grant.scope.consent.is_some()).expect("native grant");
    let service = f.service().agent_execution_required();
    let backend = descriptor(&f).await;
    let now = UtcTimestamp::now();
    let mut policy = waiting.policy(now, service.runtime);
    policy.grants = &grants;
    let PolicyAuthorization::Allow { mut authorization } =
        aura_permission_engine::policy::authorize(&policy, &backend, None)
    else {
        panic!("session consent covers this command")
    };
    let (cancel, receiver) = tokio::sync::watch::channel(false);
    let store = aura_agent_execution::agent_execution::TestReservation {
        service,
        call: waiting.clone(),
        cancel: receiver,
    };
    assert!(store.recheck_after_wait(&authorization, &backend).is_none());
    authorization.decided_at = UtcTimestamp::from_value(now.value() - time::Duration::minutes(6));
    authorization.expires_at = UtcTimestamp::from_value(now.value() - time::Duration::minutes(1));
    let check = || store.recheck_after_wait(&authorization, &backend).expect("expired decision");
    let fresh = check().await.expect("consent is still live");
    assert_eq!(fresh.scope, authorization.scope);
    assert_eq!(fresh.basis, authorization.basis);
    assert!(fresh.expires_at > now);
    cancel.send(true).expect("cancel");
    assert!(check().await.is_err());
    cancel.send(false).expect("test a separate revocation");
    f.service()
        .broker
        .lock()
        .expect("store")
        .database
        .unit_of_work(|tx| {
            aura_persistence_v2::security::revoke(
                tx,
                grant.grant_id,
                grant.revision,
                grant.scope.consent.as_ref(),
                UtcTimestamp::now(),
            )
        })
        .expect("withdraw native consent");
    assert!(check().await.is_err());
}

#[tokio::test]
async fn a_live_running_consent_selects_compat_and_never_legacy() {
    let f = Fixture::with_exposure(PermissionMode::ReadOnly, &["shell.cmd"]).await;
    let args = |script| json!({"script":script,"requires_network":false,"working_directory":".","stdin":"","timeout_ms":1000,"max_output_bytes":4096});
    let batch = f.admit(&[("shell.cmd", args("echo approved")), ("shell.cmd", args("echo later"))]);
    let approved = &batch.calls[&batch.batch.calls[0].tool_call_id];
    let later = &batch.calls[&batch.batch.calls[1].tool_call_id];
    assert_ne!(
        approved.operation.fingerprint, later.operation.fingerprint,
        "a different operation reuses only the explicit scope"
    );
    let grants = running_grants(&f, approved, later, ApprovalDecisionKind::AllowSession);
    assert!(
        grants.iter().any(|grant| grant.scope.consent.is_some()),
        "the production Store records the running answer"
    );
    let compat = descriptor(&f).await;
    let mut policy =
        later.policy(UtcTimestamp::now(), f.service().agent_execution_required().runtime);
    policy.grants = &grants;
    let candidates = vec![candidate(legacy_restricted(&compat)), candidate(compat)];
    assert_compat(
        f.service().agent_execution_required().select_backend(&policy, &candidates, None).await,
    );
}
