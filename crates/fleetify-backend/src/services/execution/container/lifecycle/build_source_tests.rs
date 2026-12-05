use super::*;

/// BuildKit interleaves step headers with timing and output lines under
/// the same `#N` prefix. Only the headers belong in the session — the
/// rest is build noise that would drown the status.
#[test]
fn only_step_headers_stream_into_the_session() {
    assert_eq!(
        build_step_header("#7 [3/5] RUN npm ci").as_deref(),
        Some("[3/5] RUN npm ci")
    );
    assert_eq!(
        build_step_header("#2 [internal] load build definition from Dockerfile").as_deref(),
        Some("[internal] load build definition from Dockerfile")
    );
    for noise in [
        "#7 0.412 added 231 packages",
        "#7 DONE 1.2s",
        "#7 CACHED",
        "Sending build context to Docker daemon",
        "Step 3/5 : RUN npm ci",
        "#abc [x] not a number",
    ] {
        assert!(
            build_step_header(noise).is_none(),
            "streamed noise: {noise}"
        );
    }
}

#[test]
fn built_image_tags_are_deterministic_and_session_scoped() {
    let a = image_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789");
    assert_eq!(a, image_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789"));
    assert!(a.starts_with("fleetify-img-"));
    assert_ne!(a, image_name_for("00000000-1111-2222-3333-444444444444"));
}

/// Relative is the normal case ("Dockerfile", "docker-compose.yml");
/// an absolute path must pass through untouched rather than being
/// glued onto the project dir.
#[test]
fn project_files_resolve_relative_to_the_workdir() {
    let rel = resolve_project_file("/home/me/proj", "docker/Dockerfile.dev");
    assert_eq!(
        rel,
        std::path::Path::new("/home/me/proj/docker/Dockerfile.dev")
    );
    let abs = if cfg!(windows) {
        r"C:\x\Dockerfile"
    } else {
        "/x/Dockerfile"
    };
    assert_eq!(
        resolve_project_file("/home/me/proj", abs),
        std::path::Path::new(abs)
    );
}
