use super::*;
use document::entities::{PolyfaceFace, PolyfaceMesh, PolyfaceVertex};
use document::types::{Transparency, Vector3};

/// A square of a red material as see-through as `opacity` says, itself
/// `transparency` percent transparent: the drawn face's alpha, as the material
/// and as the mesh colour carry it.
fn drawn_alpha(opacity: f64, transparency: f64) -> (f32, f32) {
    let mut scene = Scene::new();
    let handle = scene.session.document.allocate_handle();
    let mut material = document::objects::Material::new();
    material.handle = handle;
    material.name = "Glass".into();
    material.opacity_percent = opacity;
    scene
        .session
        .document
        .objects
        .insert(handle, document::objects::ObjectType::Material(Box::new(material)));
    let mut mesh = PolyfaceMesh::new();
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
        mesh.add_vertex(PolyfaceVertex::new(Vector3::new(x, y, 0.0)));
    }
    mesh.add_face(PolyfaceFace::quad(1, 2, 3, 4));
    let mut entity = EntityType::PolyfaceMesh(mesh);
    let common = entity.common_mut();
    common.material_flags = 3;
    common.material_handle = Some(handle);
    common.transparency = Transparency::from_percent(transparency / 100.0);
    scene.add_entity(entity);
    let sets = scene.meshes_arc();
    assert_eq!(sets.len(), 1);
    let material = sets[0].material.as_ref().expect("a material");
    assert_eq!(material.handle, Some(handle));
    (material.diffuse[3], sets[0].display_color().expect("a colour")[3])
}

fn assert_alpha(drawn: (f32, f32), expected: f32) {
    assert!((drawn.0 - expected).abs() < 0.01, "material {drawn:?}, not {expected}");
    assert!((drawn.1 - expected).abs() < 0.01, "mesh {drawn:?}, not {expected}");
}

#[test]
fn a_see_through_material_is_drawn_see_through() {
    assert_alpha(drawn_alpha(0.3, 0.0), 0.3);
}

#[test]
fn an_object_s_own_transparency_adds_to_its_material_s() {
    assert_alpha(drawn_alpha(0.5, 50.0), 0.25);
}

#[test]
fn an_opaque_material_leaves_the_object_as_transparent_as_it_is() {
    assert_alpha(drawn_alpha(1.0, 0.0), 1.0);
    assert_alpha(drawn_alpha(1.0, 50.0), 0.5);
}

#[test]
fn a_mesh_follows_its_layer_s_colour_without_a_copy_of_its_own() {
    let mut scene = Scene::new();
    let mut mesh = PolyfaceMesh::new();
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)] {
        mesh.add_vertex(PolyfaceVertex::new(Vector3::new(x, y, 0.0)));
    }
    mesh.add_face(PolyfaceFace::triangle(1, 2, 3));
    let handle = scene.add_entity(EntityType::PolyfaceMesh(mesh));
    for (aci, rgb) in [(1, [1.0, 0.0, 0.0]), (5, [0.0, 0.0, 1.0])] {
        scene.session.document.layers.get_mut("0").expect("layer 0").color = document::types::Color::Index(aci);
        scene.bump_geometry();
        let sets = scene.meshes_arc();
        assert_eq!(sets[0].display_color().expect("a colour")[..3], rgb);
        let own = &scene.models.meshes[&handle];
        assert_eq!(sets[0].lods.as_ptr(), own.lods.as_ptr());
        assert_eq!(sets[0].edge_verts.len(), 6);
        assert_eq!(sets[0].edge_verts.as_ptr(), own.edge_verts.as_ptr());
        assert_eq!(sets[0].edge_verts_low.as_ptr(), own.edge_verts_low.as_ptr());
    }
}
