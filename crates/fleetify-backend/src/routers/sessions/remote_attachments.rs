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
/// session's attached servers; answers with them as `GET` does.
pub(super) async fn put_remote_attachments(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(items): Json<Vec<AttachmentInput>>,
) -> Result<Json<Vec<AttachmentView>>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let servers = attachments::replace(&st.auth.pool, &id, Some(&user.id), &items)
        .await
        .map_err(|e| match e {
            AttachError::Invalid(message) => ApiError::BadRequest(message),
            AttachError::Db(e) => e.into(),
        })?;
    Ok(Json(servers.iter().map(AttachmentView::from).collect()))
}
