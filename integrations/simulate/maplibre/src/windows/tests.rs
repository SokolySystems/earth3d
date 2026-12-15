use super::{Facades, LayerDrawKind, StyleLayerId};

#[test]
fn a_custom_cockpit_layer_does_not_repaint_unrelated_city_draws() {
    let lights = Facades::new([-74., 40., -73., 41.]).with_vector("cockpit-buildings");
    let cockpit = StyleLayerId::intern("cockpit-buildings");
    assert!(lights.accepts(LayerDrawKind::ExtrusionColor, cockpit));
    assert!(!lights.accepts(LayerDrawKind::MeshOpaque, cockpit));
    assert!(!lights.accepts(LayerDrawKind::VectorCircle, cockpit));
    for id in ["buildings", "buildings-meshes", "earth3d-curbs"] {
        let other = StyleLayerId::intern(id);
        assert!(!lights.accepts(LayerDrawKind::ExtrusionColor, other));
        assert!(!lights.accepts(LayerDrawKind::MeshOpaque, other));
        assert!(!lights.accepts(LayerDrawKind::VectorCircle, other));
    }
}
