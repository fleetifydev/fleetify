//! Checking a bearer token against the signing keys and the issuer.

use super::*;

// ── Token validation ────────────────────────────────────────────────
pub async fn validate_token(
    token: &str,
    cfg: &AuthConfig,
    jwks: &JwksCache,
) -> Result<Principal, AuthError> {
    let header = decode_header(token).map_err(|e| AuthError::BadHeader(e.to_string()))?;
    let kid = header.kid.ok_or(AuthError::MissingKid)?;

    let key = jwks
        .get_signing_key(&kid)
        .await?
        .ok_or(AuthError::UnknownKey)?;

    // Allowlist (parity with Python JWT_ALGORITHMS = EdDSA/RS256/ES256),
    // then validate with the token's OWN alg. jsonwebtoken rejects a
    // multi-family `algorithms` vec against a single-family key as an
    // algorithm-confusion mitigation, so we pass exactly the header alg —
    // which is consistent with the kid-selected JWKS key.
    let alg = header.alg;
    if !matches!(alg, Algorithm::EdDSA | Algorithm::RS256 | Algorithm::ES256) {
        return Err(AuthError::Invalid(format!("Disallowed alg: {alg:?}")));
    }
    // The kid selects a key for one algorithm: a token naming another is
    // refused here rather than by the signature check.
    if alg != key.alg {
        return Err(AuthError::Invalid(format!(
            "alg {alg:?} doesn't match the key's {:?}",
            key.alg
        )));
    }
    let mut v = Validation::new(alg);
    v.leeway = 60;
    // Off by default in jsonwebtoken: a token isn't good before its `nbf`,
    // with the same leeway as `exp`.
    v.validate_nbf = true;
    v.set_audience(&[cfg.expected_audience.as_str()]);
    v.set_issuer(&[cfg.auth_base.as_str()]);
    // jsonwebtoken treats a claim of the wrong JSON type as absent, and
    // rejects an absent claim only when it is required: requiring `aud` and
    // `iss` as well as `exp` keeps a malformed one from skipping its check.
    v.set_required_spec_claims(&["exp", "aud", "iss"]);

    let data = decode::<serde_json::Value>(token, &key.key, &v).map_err(|e| {
        use jsonwebtoken::errors::ErrorKind::*;
        match e.kind() {
            ExpiredSignature => AuthError::Expired,
            InvalidAudience => AuthError::BadAudience,
            InvalidIssuer => AuthError::BadIssuer,
            _ => AuthError::Invalid(e.to_string()),
        }
    })?;

    let claims = data.claims;
    let sub = claims
        .get("sub")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AuthError::Invalid("missing sub".into()))?
        .to_string();
    let email = claims
        .get("email")
        .and_then(|v| v.as_str())
        .map(String::from);
    let name = claims
        .get("name")
        .and_then(|v| v.as_str())
        .map(String::from);

    Ok(Principal {
        sub,
        email,
        name,
        raw_claims: claims,
    })
}
