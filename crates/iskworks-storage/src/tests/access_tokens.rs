use super::*;
use crate::{PgAccessTokenRepository, PgAdminRepository};
use iskworks_core::{
    AccessTokenId, AccessTokenRepository, AdminUsersRepository, InsertAccessToken, InviteGrant,
    NewAccessToken, User, MAX_ACTIVE_ACCESS_TOKENS,
};

async fn provision(pool: &PgPool, character_id: i64) -> User {
    PgUserRepository::new(pool.clone())
        .claim_unclaimed_workspace_or_provision(
            EveIdentity {
                character_id,
                character_name: format!("Pilot {character_id}"),
            },
            InviteGrant::NotRequired,
        )
        .await
        .unwrap()
}

fn new_token(user: &User, hash: &str, created_at: DateTime<Utc>) -> NewAccessToken {
    NewAccessToken {
        id: AccessTokenId::new(),
        user_id: user.id,
        name: hash.to_string(),
        token_hash: hash.to_string(),
        token_hint: "a1b2".to_string(),
        created_at,
        expires_at: created_at + Duration::days(30),
    }
}

async fn insert(repo: &PgAccessTokenRepository, new: NewAccessToken) -> AccessTokenId {
    match repo.insert(new, MAX_ACTIVE_ACCESS_TOKENS).await.unwrap() {
        InsertAccessToken::Inserted(summary) => summary.id,
        other => panic!("expected an insert, got {other:?}"),
    }
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_token_resolves_to_its_own_user(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let (a, b) = (provision(&pool, 1).await, provision(&pool, 2).await);
    let now = Utc::now();
    let a_token = insert(&repo, new_token(&a, "a", now)).await;
    insert(&repo, new_token(&b, "b", now)).await;

    let resolved = repo.resolve("a", now).await.unwrap().unwrap();
    assert_eq!(resolved.token_id, a_token);
    assert_eq!(resolved.user.user_id, a.id);
    assert_eq!(resolved.user.workspace_id, a.workspace_id);
    assert_eq!(resolved.user.eve_character_id, 1);
    assert_eq!(resolved.user.eve_character_name, "Pilot 1");
    let other = repo.resolve("b", now).await.unwrap().unwrap();
    assert_eq!(other.user.workspace_id, b.workspace_id);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn dead_tokens_do_not_resolve(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let user = provision(&pool, 1).await;
    let now = Utc::now();
    insert(&repo, new_token(&user, "live", now)).await;
    insert(&repo, new_token(&user, "expired", now - Duration::days(31))).await;
    let revoked = insert(&repo, new_token(&user, "revoked", now)).await;
    assert!(repo.delete(user.id, revoked).await.unwrap());

    for hash in ["unknown", "expired", "revoked"] {
        assert_eq!(repo.resolve(hash, now).await.unwrap(), None, "{hash}");
    }
    assert!(repo.resolve("live", now).await.unwrap().is_some());

    // Plain SQL, so the row is still there and only the join refuses it.
    sqlx::query("UPDATE users SET disabled_at = now() WHERE id = $1")
        .bind(user.id.0)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(repo.resolve("live", now).await.unwrap(), None);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn users_list_and_delete_only_their_own_tokens(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let (a, b) = (provision(&pool, 1).await, provision(&pool, 2).await);
    let now = Utc::now();
    insert(&repo, new_token(&a, "expired", now - Duration::days(40))).await;
    let newest = insert(&repo, new_token(&a, "newest", now)).await;
    insert(&repo, new_token(&a, "older", now - Duration::days(1))).await;
    insert(&repo, new_token(&b, "other", now)).await;

    let listed = repo.list(a.id).await.unwrap();
    let names: Vec<_> = listed.iter().map(|token| token.name.as_str()).collect();
    assert_eq!(names, ["newest", "older", "expired"]);
    assert_eq!(listed[0].token_hint, "a1b2");
    assert_eq!(listed[0].last_used_at, None);

    assert!(!repo.delete(b.id, newest).await.unwrap());
    assert!(repo.resolve("newest", now).await.unwrap().is_some());
    assert!(repo.delete(a.id, newest).await.unwrap());
    assert!(!repo.delete(a.id, newest).await.unwrap(), "already gone");
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn the_limit_counts_active_tokens_and_holds_under_concurrency(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let user = provision(&pool, 1).await;
    let now = Utc::now();
    insert(&repo, new_token(&user, "expired", now - Duration::days(31))).await;
    for n in 0..MAX_ACTIVE_ACCESS_TOKENS - 1 {
        insert(&repo, new_token(&user, &format!("t{n}"), now)).await;
    }

    // One place left. Hold the user's row until both inserts are waiting for
    // it, so they really overlap.
    let mut gate = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user.id.0)
        .execute(&mut *gate)
        .await
        .unwrap();
    let (left, right, ()) = tokio::join!(
        repo.insert(new_token(&user, "left", now), MAX_ACTIVE_ACCESS_TOKENS),
        repo.insert(new_token(&user, "right", now), MAX_ACTIVE_ACCESS_TOKENS),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            gate.commit().await.unwrap();
        }
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    let refused = outcomes
        .iter()
        .filter(|outcome| **outcome == InsertAccessToken::LimitReached)
        .count();
    assert_eq!(refused, 1, "{outcomes:?}");
    assert_eq!(
        repo.list(user.id).await.unwrap().len() as i64,
        MAX_ACTIVE_ACCESS_TOKENS + 1,
        "ten active and one expired"
    );
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_disabled_user_cannot_get_a_token(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let user = provision(&pool, 1).await;
    let admin = PgAdminRepository::new(pool.clone());
    assert!(admin.set_user_disabled(user.id, true).await.unwrap());

    let outcome = repo
        .insert(new_token(&user, "late", Utc::now()), 10)
        .await
        .unwrap();
    assert_eq!(outcome, InsertAccessToken::UserUnavailable);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn last_use_is_recorded_at_most_every_five_minutes(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let user = provision(&pool, 1).await;
    // Whole seconds, so the value survives Postgres's microseconds.
    let start = DateTime::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    insert(&repo, new_token(&user, "t", start)).await;

    for (minutes, expected) in [(0, 0), (4, 0), (5, 5), (9, 5), (10, 10)] {
        let now = start + Duration::minutes(minutes);
        assert!(repo.resolve("t", now).await.unwrap().is_some());
        assert_eq!(
            repo.list(user.id).await.unwrap()[0].last_used_at,
            Some(start + Duration::minutes(expected)),
            "after {minutes} minutes"
        );
    }
}

/// A workspace erase holds the row for as long as it runs.
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn resolving_does_not_wait_for_a_locked_row(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let user = provision(&pool, 1).await;
    let now = Utc::now();
    insert(&repo, new_token(&user, "t", now)).await;

    let mut erase = pool.begin().await.unwrap();
    sqlx::query("DELETE FROM access_tokens WHERE user_id = $1")
        .bind(user.id.0)
        .execute(&mut *erase)
        .await
        .unwrap();
    let resolved = tokio::time::timeout(std::time::Duration::from_secs(5), repo.resolve("t", now))
        .await
        .expect("must not block on the lock")
        .unwrap();
    assert!(resolved.is_some(), "the erase has not committed yet");
    erase.rollback().await.unwrap();
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn disabling_a_user_removes_their_tokens_for_good(pool: PgPool) {
    let repo = PgAccessTokenRepository::new(pool.clone());
    let admin = PgAdminRepository::new(pool.clone());
    let (a, b) = (provision(&pool, 1).await, provision(&pool, 2).await);
    let now = Utc::now();
    insert(&repo, new_token(&a, "a", now)).await;
    insert(&repo, new_token(&b, "b", now)).await;

    assert!(admin.set_user_disabled(a.id, true).await.unwrap());
    assert!(repo.list(a.id).await.unwrap().is_empty());
    assert!(admin.set_user_disabled(a.id, false).await.unwrap());
    assert_eq!(repo.resolve("a", now).await.unwrap(), None);
    assert!(repo.resolve("b", now).await.unwrap().is_some());
}
