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

#[test]
fn opt_in_emission_mask_keeps_lamp_color_and_replaces_opaque_alpha() {
    use super::{Surface, pipeline};
    let plugin = Facades::new([-74., 40., -73., 41.]);
    assert!(!plugin.emission_mask);
    assert!(plugin.with_emission_mask().emission_mask);
    let rgba = wgpu::ColorTargetState {
        format: wgpu::TextureFormat::Rgba8Unorm,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    };
    for kind in [Surface::Lamp, Surface::UniformLamp] {
        let mut target = rgba.clone();
        pipeline::mask_blend(&mut target, kind);
        let blend = target.blend.unwrap();
        assert_eq!(blend.color, wgpu::BlendState::ALPHA_BLENDING.color);
        assert_eq!(blend.alpha.src_factor, wgpu::BlendFactor::Zero);
        assert_eq!(blend.alpha.dst_factor, wgpu::BlendFactor::OneMinusSrcAlpha);
    }
    for kind in [
        Surface::Mesh,
        Surface::Vector,
        Surface::Uniform,
        Surface::Compact,
    ] {
        let mut target = rgba.clone();
        pipeline::mask_blend(&mut target, kind);
        assert!(target.blend.is_none());
    }
}
