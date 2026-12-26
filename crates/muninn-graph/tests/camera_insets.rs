use muninn_graph::Camera;

#[test]
fn fitted_camera_respects_chrome_insets() {
    let (bounds, view, insets) = (
        [0.0, 0.0, 400.0, 300.0],
        [800.0, 600.0],
        [0.0, 80.0, 0.0, 120.0],
    );
    let cam = Camera::fitted_to_inset(bounds, view, insets).expect("viewport");
    let (c, tl, br) = (
        cam.screen([200.0, 150.0]),
        cam.screen([0.0, 0.0]),
        cam.screen([400.0, 300.0]),
    );
    assert!((c[0] - 400.0).abs() < 1e-3 && (c[1] - 280.0).abs() < 1e-3);
    assert!(tl[1] >= insets[1] && br[1] <= view[1] - insets[3]);
    assert!(
        Camera::fitted_to_inset(
            [0.0, 0.0, 400.0, 1000.0],
            [800.0, 400.0],
            [0.0, 44.0, 0.0, 164.0]
        )
        .is_none(),
        "bounds that cannot fit at the minimum zoom are refused"
    );
}
