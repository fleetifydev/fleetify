//! The servers attached to a session.

use super::*;
use crate::services::remote::attachments::{self, AttachError, AttachmentInput, AttachmentView};

/// `GET /api/sessions/{id}/remote-attachments` — the servers attached to
/// the session, by name.
pub(super) async fn get_remote_attachments(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<AttachmentView>>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let servers = attachments::load_for_session(&st.auth.pool, &id, Some(&user.id)).await?;
    Ok(Json(servers.iter().map(AttachmentView::from).collect()))
}

/// `PUT /api/sessions/{id}/remote-attachments` — makes the body the
/// session's attached servers; answers with them as `GET` does. A session
/// that runs on a server may attach others, never its own.
pub(super) async fn put_remote_attachments(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(items): Json<Vec<AttachmentInput>>,
) -> Result<Json<Vec<AttachmentView>>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    if let Some(own) = s
        .remote_connection_id
        .as_deref()
        .filter(|_| s.runs_on_server())
    {
        if items.iter().any(|i| i.connection_id == own) {
            let name = crate::services::remote::store::get(&st.auth.pool, Some(&user.id), own)
                .await?
                .map(|c| c.name)
                .unwrap_or_default();
            return Err(ApiError::BadRequest(
                crate::services::remote::run_target::own_server_message(&name),
            ));
        }
    }
    let servers = attachments::replace(&st.auth.pool, &id, Some(&user.id), &items)
        .await
        .map_err(|e| match e {
            AttachError::Invalid(message) => ApiError::BadRequest(message),
            AttachError::Db(e) => e.into(),
        })?;
    Ok(Json(servers.iter().map(AttachmentView::from).collect()))
}
