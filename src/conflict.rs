//! Check concrete registrations on demand. A ServeMux rejects overlapping
//! patterns when neither is strictly more specific, including identical sets.
use crate::{
    Route, Sources, open_checked,
    pattern::{Framework, Segment},
    source_label, title,
};
use openidea_plugin::{Error, Location, PickItem, Project, host};
use std::collections::BTreeMap;

pub struct Pair {
    pub indices: [usize; 2],
    pub example: Option<String>,
}

fn mux_example(left: &Route, right: &Route) -> Option<String> {
    use Segment::*;
    let (a, b) = (
        left.endpoint.method.as_deref(),
        right.endpoint.method.as_deref(),
    );
    // Track whether each side accepts something the other side rejects.
    let (method, mut wider_left, mut wider_right) = match (a, b) {
        _ if a == b => (a.unwrap_or("GET"), false, false),
        (None, Some(m)) => (m, true, false),
        (Some(m), None) => (m, false, true),
        (Some("GET"), Some("HEAD")) => ("HEAD", true, false),
        (Some("HEAD"), Some("GET")) => ("HEAD", false, true),
        _ => return None,
    };
    let (a, b) = (&left.pattern.segments, &right.pattern.segments);
    if (a.len() < b.len() && !matches!(a.last(), Some(Rest { .. })))
        || (b.len() < a.len() && !matches!(b.last(), Some(Rest { .. })))
    {
        return None;
    }
    for (x, y) in a.iter().zip(b) {
        match (x, y) {
            _ if x == y => {}
            (Rest { .. }, _) => wider_left = true,
            (_, Rest { .. }) => wider_right = true,
            (Parameter, Literal(v)) if !v.is_empty() && v != "/" => wider_left = true,
            (Literal(v), Parameter) if !v.is_empty() && v != "/" => wider_right = true,
            _ => return None,
        }
    }
    if wider_left != wider_right {
        return None;
    }
    let mut example = format!("{method} ");
    if let Some(host) = &left.host {
        example.push_str("http://");
        example.push_str(host);
    }
    for i in 0..a.len().max(b.len()) {
        example.push('/');
        match (a.get(i), b.get(i)) {
            (Some(Literal(s)), _) | (_, Some(Literal(s))) => {
                for byte in s.bytes() {
                    if byte.is_ascii_alphanumeric()
                        || b"-_~".contains(&byte)
                        || byte == b'.' && s != "." && s != ".."
                    {
                        example.push(byte as char);
                    } else {
                        example.push_str(&format!("%{byte:02X}"));
                    }
                }
            }
            _ => example.push_str("value"),
        }
    }
    Some(example)
}

pub fn find(routes: &[Route]) -> (Vec<Pair>, bool) {
    let mut pairs = Vec::new();
    let mut exact = BTreeMap::new();
    let mut groups = BTreeMap::new();
    // Index all repeated registrations first. Two literal-only paths can't
    // have a cross-overlap, so a large static table needs no pairwise scan.
    for (i, r) in routes.iter().enumerate() {
        let scope = (r.root_router, &r.host);
        let mux = r.pattern.framework == Framework::Http;
        let key = (scope, &r.endpoint.method, &r.pattern.segments);
        if let Some(first) = exact.insert(key, i) {
            pairs.push(Pair {
                indices: [first, i],
                example: if mux {
                    mux_example(&routes[first], r)
                } else {
                    None
                },
            });
        }
        if pairs.len() >= 200 {
            return (pairs, true);
        }
        if mux {
            groups.entry(scope).or_insert_with(Vec::new).push(i);
        }
    }
    // Native discovery never compares pairs. Only this command spends a
    // bounded amount of work checking wildcard patterns on each ServeMux.
    let mut remaining = 1_000_000usize;
    for group in groups.into_values().filter(|g| g.len() > 1) {
        // A conflict must agree at every literal position. Pick the most
        // selective one; always include wildcards (including shorter subtrees).
        const POSITIONS: usize = 8;
        let mut index: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut dynamic = Vec::new();
        for &i in &group {
            let segments = &routes[i].pattern.segments;
            if segments.iter().any(|s| !matches!(s, Segment::Literal(_))) {
                dynamic.push(i);
            }
            for (pos, segment) in segments.iter().take(POSITIONS).enumerate() {
                match segment {
                    Segment::Literal(s) => index.entry((pos, Some(s))).or_default().push(i),
                    Segment::Rest { .. } => {
                        for k in pos..POSITIONS {
                            index.entry((k, None)).or_default().push(i);
                        }
                    }
                    _ => index.entry((pos, None)).or_default().push(i),
                }
            }
        }
        for &i in &dynamic {
            let r = &routes[i];
            let mut candidates: [&[usize]; 2] = [&group, &[]];
            for (pos, s) in r.pattern.segments.iter().take(POSITIONS).enumerate() {
                let Segment::Literal(s) = s else { continue };
                let literals = &index[&(pos, Some(s))];
                let wildcards = index
                    .get(&(pos, None))
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if literals.len() + wildcards.len() < candidates[0].len() + candidates[1].len() {
                    candidates = [literals, wildcards];
                }
            }
            for &j in candidates.into_iter().flatten() {
                if j >= i && dynamic.binary_search(&j).is_ok() {
                    continue;
                }
                let cost = 1 + r
                    .pattern
                    .segments
                    .len()
                    .min(routes[j].pattern.segments.len());
                if remaining < cost || pairs.len() >= 200 {
                    return (pairs, true);
                }
                remaining -= cost;
                if r.pattern.segments == routes[j].pattern.segments {
                    continue;
                }
                if let Some(example) = mux_example(&routes[j], r) {
                    pairs.push(Pair {
                        indices: [j, i],
                        example: Some(example),
                    });
                }
            }
        }
    }
    (pairs, false)
}

// A shared registration helper can put both patterns on the very same line.
// In that case, link to the nearest distinct calls that supplied the patterns.
pub fn sites<'r>(a: &'r Route, b: &'r Route) -> [&'r Location; 2] {
    if a.endpoint.location == b.endpoint.location
        && let Some((x, y)) = a
            .setup
            .iter()
            .rev()
            .zip(b.setup.iter().rev())
            .find(|(x, y)| x != y)
    {
        return [x, y];
    }
    [&a.endpoint.location, &b.endpoint.location]
}

pub fn review(
    project: &Project,
    sources: &Sources,
    routes: &[Route],
    partial: bool,
) -> Result<Option<String>, Error> {
    let (pairs, limited) = find(routes);
    let partial = partial || limited;
    if pairs.is_empty() {
        return Ok(Some(if partial {
            "No conflicts found in the routes checked. Some files or comparisons were skipped."
                .into()
        } else {
            format!(
                "No conflicting ServeMux patterns or repeated routes found in {} registrations.",
                routes.len()
            )
        }));
    }
    let root = project.root()?;
    let items = pairs
        .iter()
        .enumerate()
        .map(|(i, pair)| {
            let [a, b] = pair.indices.map(|n| &routes[n]);
            let [first, second] = sites(a, b);
            let label = pair.example.as_ref().map_or_else(
                || format!("Repeated pattern · {}", title(a)),
                |req| format!("Both match {req}"),
            );
            PickItem::new(&i.to_string(), &label).description(&format!(
                "{} · {} and {} · {}",
                title(a),
                source_label(&root, first),
                title(b),
                source_label(&root, second)
            ))
        })
        .collect::<Vec<_>>();
    let note = if partial { " · Partial results" } else { "" };
    let Some(pair) = host::pick(&format!("Possible route conflicts{note}"), &items)?
        .and_then(|key| pairs.get(key.parse::<usize>().ok()?))
    else {
        return Ok(None);
    };
    let registrations = pair.indices.map(|i| &routes[i]);
    let locations = sites(registrations[0], registrations[1]);
    let options = registrations
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let link = if *locations[i] == r.endpoint.location {
                "Open registration"
            } else {
                "Open setup call"
            };
            PickItem::new(&i.to_string(), &format!("{link} · {}", title(r))).description(&format!(
                "{} · {}",
                r.handler.label,
                source_label(&root, locations[i])
            ))
        })
        .collect::<Vec<_>>();
    let reason = if pair.example.is_some() {
        "ServeMux rejects these patterns if both are registered"
    } else {
        "Check whether both routes should be registered"
    };
    if let Some(location) =
        host::pick(reason, &options)?.and_then(|key| locations.get(key.parse::<usize>().ok()?))
    {
        let evidence = registrations.iter().flat_map(|r| {
            std::iter::once(&r.endpoint.location)
                .chain(r.handler.location.as_ref())
                .chain(r.setup.iter().map(AsRef::as_ref))
        });
        open_checked(project, sources, evidence, location)?;
    }
    Ok(None)
}
