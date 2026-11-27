use super::*;

#[test]
fn the_fake_embedder_is_deterministic_normalised_and_closer_for_shared_words() {
    let f = Fake::new("fake:words@1", 64);
    let v = f
        .embed(
            Role::Document,
            &[
                "retry the push with backoff",
                "retry the push with backoff",
                "the push retries with backoff",
                "release notes for the theme",
            ],
        )
        .unwrap();
    assert_eq!(v.len(), 4);
    assert!(v.iter().all(|x| x.len() == 64));
    assert_eq!(v[0], v[1], "same text, same vector");
    let norm: f32 = v[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-5);
    assert!(cosine(&v[0], &v[2]) > cosine(&v[0], &v[3]));
    assert_eq!(f.tag(), "fake:words@1");
    let empty = f.embed(Role::Query, &[""]).unwrap();
    assert!(empty[0].iter().all(|x| *x == 0.0), "no words, zero vector");
}

#[test]
fn cosine_is_zero_for_a_zero_vector_or_another_length() {
    assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    assert_eq!(cosine(&[1.0], &[1.0, 0.0]), 0.0);
    assert!((cosine(&[1.0, 1.0], &[2.0, 2.0]) - 1.0).abs() < 1e-6);
    let mut v = vec![3.0, 4.0];
    normalize(&mut v);
    assert_eq!(v, vec![0.6, 0.8]);
    let mut z = vec![0.0, 0.0];
    normalize(&mut z);
    assert_eq!(z, vec![0.0, 0.0]);
}
