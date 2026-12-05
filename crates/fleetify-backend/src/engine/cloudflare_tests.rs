use super::cloudflare_base_url_for_account;

#[test]
fn builds_account_scoped_base_url() {
    assert_eq!(
        cloudflare_base_url_for_account("abc123"),
        "https://api.cloudflare.com/client/v4/accounts/abc123/ai/v1"
    );
}
