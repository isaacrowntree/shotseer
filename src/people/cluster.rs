//! Grouping faces into persons, incrementally: faces already in a person stay there; each new
//! face joins the person whose mean identity vector is closest if it's similar enough (never one
//! the user said it isn't), else it starts a new group; groups that end up close merge; groups
//! with at least [`MIN_FACES`] faces become persons. Best faces go first, so persons are seeded
//! by sharp, frontal faces rather than blurry ones.

use std::collections::HashMap;

/// A group needs this many faces to become a person (a stranger in one photo isn't one).
pub const MIN_FACES: usize = 2;

/// One face as the clustering sees it.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: i64,
    /// Unit vector.
    pub vec: Vec<f32>,
    pub person: Option<i64>,
    /// Quality: better faces are placed first.
    pub quality: f32,
    /// Persons this face mustn't join.
    pub not: Vec<i64>,
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

struct Group {
    sum: Vec<f32>,
    unit: Vec<f32>,
    members: Vec<usize>,
    person: Option<i64>,
}

impl Group {
    fn new(dim: usize, person: Option<i64>) -> Group {
        Group { sum: vec![0.0; dim], unit: vec![0.0; dim], members: vec![], person }
    }
    fn add(&mut self, k: usize, v: &[f32]) {
        self.members.push(k);
        for (s, x) in self.sum.iter_mut().zip(v) {
            *s += x;
        }
        self.renorm();
    }
    fn absorb(&mut self, o: Group) {
        self.members.extend(o.members);
        for (s, x) in self.sum.iter_mut().zip(&o.sum) {
            *s += x;
        }
        self.renorm();
    }
    fn renorm(&mut self) {
        let l = self.sum.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        for (u, s) in self.unit.iter_mut().zip(&self.sum) {
            *u = s / l;
        }
    }
}

/// The outcome: each face's person (by index into `items`), with new persons numbered by
/// `new_person`.
pub fn assign(items: &[Item], join: f32, mut new_person: impl FnMut(&[usize]) -> i64) -> Vec<Option<i64>> {
    let Some(dim) = items.first().map(|i| i.vec.len()) else { return vec![] };
    let mut groups: Vec<Group> = Vec::new();
    let mut of_person: HashMap<i64, usize> = HashMap::new();
    for (k, it) in items.iter().enumerate() {
        if let Some(p) = it.person {
            let g = *of_person.entry(p).or_insert_with(|| {
                groups.push(Group::new(dim, Some(p)));
                groups.len() - 1
            });
            groups[g].add(k, &it.vec);
        }
    }
    let mut order: Vec<usize> = (0..items.len()).filter(|&k| items[k].person.is_none()).collect();
    order.sort_by(|&a, &b| items[b].quality.total_cmp(&items[a].quality).then(items[a].id.cmp(&items[b].id)));
    for k in order {
        let it = &items[k];
        let best = groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.person.is_none_or(|p| !it.not.contains(&p)))
            .map(|(g, grp)| (g, dot(&it.vec, &grp.unit)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((g, s)) if s >= join => groups[g].add(k, &it.vec),
            _ => {
                let mut g = Group::new(dim, None);
                g.add(k, &it.vec);
                groups.push(g);
            }
        }
    }
    // Merge groups that came out close (order effects), closest first, checking each pair again
    // on the merged means; never two different persons, never across a "not this person".
    let mut pairs: Vec<(usize, usize, f32)> = Vec::new();
    for a in 0..groups.len() {
        for b in a + 1..groups.len() {
            if groups[a].person.is_some() && groups[b].person.is_some() {
                continue;
            }
            let s = dot(&groups[a].unit, &groups[b].unit);
            if s >= join {
                pairs.push((a, b, s));
            }
        }
    }
    pairs.sort_by(|x, y| y.2.total_cmp(&x.2));
    let mut root: Vec<usize> = (0..groups.len()).collect();
    fn find(root: &mut [usize], mut k: usize) -> usize {
        while root[k] != k {
            root[k] = root[root[k]];
            k = root[k];
        }
        k
    }
    let mut groups: Vec<Option<Group>> = groups.into_iter().map(Some).collect();
    for (a, b, _) in pairs {
        let (ra, rb) = (find(&mut root, a), find(&mut root, b));
        if ra == rb {
            continue;
        }
        let (Some(ga), Some(gb)) = (groups[ra].as_ref(), groups[rb].as_ref()) else { continue };
        if (ga.person.is_some() && gb.person.is_some()) || dot(&ga.unit, &gb.unit) < join || forbidden(items, ga, gb) {
            continue;
        }
        let Some(gb) = groups[rb].take() else { continue };
        let Some(ga) = groups[ra].as_mut() else { continue };
        if ga.person.is_none() {
            ga.person = gb.person;
        }
        ga.absorb(gb);
        root[rb] = ra;
    }
    let groups: Vec<Group> = groups.into_iter().flatten().collect();
    let mut out = vec![None; items.len()];
    for g in groups {
        let person = match g.person {
            Some(p) => Some(p),
            None if g.members.len() >= MIN_FACES => Some(new_person(&g.members)),
            None => None,
        };
        for m in g.members {
            out[m] = person;
        }
    }
    out
}

/// Merging these groups would put a face into a person it was taken out of.
fn forbidden(items: &[Item], a: &Group, b: &Group) -> bool {
    let check = |p: Option<i64>, other: &Group| p.is_some_and(|p| other.members.iter().any(|&m| items[m].not.contains(&p)));
    check(a.person, b) || check(b.person, a)
}

/// Pairwise precision, recall and F1 of a clustering against the truth (labels per item;
/// None = left out, which counts as its own singleton).
pub fn pairwise_f1(truth: &[u32], got: &[Option<i64>]) -> (f64, f64, f64) {
    let mut by_pair: HashMap<(u32, Option<i64>), u64> = HashMap::new();
    let mut by_t: HashMap<u32, u64> = HashMap::new();
    let mut by_g: HashMap<i64, u64> = HashMap::new();
    for (t, g) in truth.iter().zip(got) {
        *by_t.entry(*t).or_default() += 1;
        if let Some(g) = g {
            *by_g.entry(*g).or_default() += 1;
            *by_pair.entry((*t, Some(*g))).or_default() += 1;
        }
    }
    let pairs = |n: u64| n * n.saturating_sub(1) / 2;
    let tp: u64 = by_pair.values().map(|&n| pairs(n)).sum();
    let pred: u64 = by_g.values().map(|&n| pairs(n)).sum();
    let real: u64 = by_t.values().map(|&n| pairs(n)).sum();
    let p = if pred > 0 { tp as f64 / pred as f64 } else { 1.0 };
    let r = if real > 0 { tp as f64 / real as f64 } else { 1.0 };
    (p, r, if p + r > 0.0 { 2.0 * p * r / (p + r) } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unit vectors around `axis` with a little spread.
    fn near(axis: usize, wobble: f32, k: usize) -> Vec<f32> {
        let mut v = [0f32; 16];
        v[axis] = 1.0;
        v[(axis + 1 + k % 3) % 16] = wobble;
        let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter().map(|x| x / l).collect()
    }

    fn item(id: i64, vec: Vec<f32>) -> Item {
        Item { id, vec, person: None, quality: 1.0, not: vec![] }
    }

    #[test]
    fn groups_new_faces_and_keeps_strangers_out() {
        let mut items: Vec<Item> = (0..5).map(|k| item(k, near(0, 0.3, k as usize))).collect();
        items.extend((5..9).map(|k| item(k, near(5, 0.3, k as usize))));
        items.push(item(9, near(10, 0.0, 0))); // a stranger, once
        let mut next = 100;
        let out = assign(&items, 0.6, |_| {
            next += 1;
            next
        });
        assert!(out[..5].iter().all(|p| *p == out[0] && p.is_some()));
        assert!(out[5..9].iter().all(|p| *p == out[5] && p.is_some()));
        assert_ne!(out[0], out[5]);
        assert_eq!(out[9], None);
        let truth: Vec<u32> = vec![0, 0, 0, 0, 0, 1, 1, 1, 1, 2];
        assert_eq!(pairwise_f1(&truth, &out), (1.0, 1.0, 1.0));
    }

    #[test]
    fn new_photos_join_existing_persons_but_not_where_refused() {
        let mut items: Vec<Item> = (0..3).map(|k| Item { person: Some(7), ..item(k, near(0, 0.3, k as usize)) }).collect();
        items.push(item(3, near(0, 0.2, 1)));
        items.push(Item { not: vec![7], ..item(4, near(0, 0.25, 2)) });
        items.push(Item { not: vec![7], ..item(5, near(0, 0.22, 0)) });
        let out = assign(&items, 0.6, |_| 50);
        assert_eq!(&out[..4], &[Some(7); 4]);
        // The two refused faces don't join 7; they're alike, so they form their own person.
        assert_eq!(&out[4..], &[Some(50), Some(50)]);
    }

    #[test]
    fn two_persons_never_merge_by_themselves() {
        let a: Vec<Item> = (0..2).map(|k| Item { person: Some(1), ..item(k, near(0, 0.1, 0)) }).collect();
        let b: Vec<Item> = (2..4).map(|k| Item { person: Some(2), ..item(k, near(0, 0.12, 1)) }).collect();
        let items: Vec<Item> = a.into_iter().chain(b).collect();
        let out = assign(&items, 0.5, |_| unreachable!());
        assert_eq!(out, vec![Some(1), Some(1), Some(2), Some(2)]);
    }

    #[test]
    fn f1_counts_pairs() {
        // Truth: {0,1,2}, {3}; got: {0,1}, {2,3}.
        let (p, r, f) = pairwise_f1(&[0, 0, 0, 1], &[Some(1), Some(1), Some(2), Some(2)]);
        assert!((p - 0.5).abs() < 1e-9 && (r - 1.0 / 3.0).abs() < 1e-9 && (f - 0.4).abs() < 1e-9);
    }
}
