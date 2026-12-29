//! What was on the screens before: the login leaves them switched on.
//!
//! Switching a screen off and on takes seconds with some of them, so those
//! that are wanted stay as they are and only the others are switched off.

use std::io;

use smithay::backend::drm::DrmDevice;
use smithay::reexports::drm::control::atomic::AtomicModeReq;
use smithay::reexports::drm::control::property::{self, Value};
use smithay::reexports::drm::control::{
    AtomicCommitFlags, Device as _, ResourceHandle, connector, crtc,
};

/// What sends the picture to this screen at the moment.
pub fn sender(drm: &DrmDevice, screen: &connector::Info) -> Option<crtc::Handle> {
    let encoder = drm.get_encoder(screen.current_encoder()?).ok()?;
    encoder.crtc()
}

/// Switch off whatever does not send to exactly one of the `wanted`
/// screens. Those in `ours` are left alone.
pub fn clear_others(drm: &mut DrmDevice, wanted: &[connector::Handle], ours: &[crtc::Handle]) {
    let Ok(handles) = drm.resource_handles() else {
        return;
    };
    // Not looked at anew: what counts is what is set now
    let screens = handles.connectors().iter();
    let screens = screens.filter_map(|c| drm.get_connector(*c, false).ok());
    let sent: Vec<_> = screens
        .filter_map(|s| Some((s.handle(), sender(drm, &s)?)))
        .collect();
    for &crtc in handles.crtcs().iter().filter(|c| !ours.contains(c)) {
        let to: Vec<_> = sent.iter().filter(|s| s.1 == crtc).map(|s| s.0).collect();
        if to.is_empty() || matches!(to[..], [one] if wanted.contains(&one)) {
            continue;
        }
        tracing::info!("{crtc:?} is not needed, switched off");
        if let Err(error) = switch_off(drm, crtc, &to) {
            tracing::warn!("not switched off, so all are: {error}");
            if let Err(error) = drm.reset_state() {
                tracing::warn!("the screens stay as they were: {error}");
            }
            return;
        }
    }
}

fn switch_off(drm: &DrmDevice, crtc: crtc::Handle, to: &[connector::Handle]) -> io::Result<()> {
    let mut request = AtomicModeReq::new();
    for &screen in to {
        let id = property(drm, screen, "CRTC_ID")?;
        request.add_property(screen, id, Value::CRTC(None));
    }
    for plane in drm.plane_handles()? {
        if drm.get_plane(plane)?.crtc() == Some(crtc) {
            let id = property(drm, plane, "CRTC_ID")?;
            request.add_property(plane, id, Value::CRTC(None));
            let id = property(drm, plane, "FB_ID")?;
            request.add_property(plane, id, Value::Framebuffer(None));
        }
    }
    let id = property(drm, crtc, "ACTIVE")?;
    request.add_property(crtc, id, Value::Boolean(false));
    let id = property(drm, crtc, "MODE_ID")?;
    request.add_property(crtc, id, Value::Blob(0));
    drm.atomic_commit(AtomicCommitFlags::ALLOW_MODESET, request)
}

fn property<T: ResourceHandle>(drm: &DrmDevice, of: T, name: &str) -> io::Result<property::Handle> {
    let all = drm.get_properties(of)?;
    let mut ids = all.iter().map(|(id, _)| *id);
    ids.find(|id| {
        let info = drm.get_property(*id);
        info.is_ok_and(|info| info.name().to_str() == Ok(name))
    })
    .ok_or_else(|| io::Error::other(format!("no {name}")))
}
