// SPDX-License-Identifier: MIT

use rune::{Runtime, render::Instance};

/// This frame's instances where the window shows them: Rune keeps a scroll view's instances
/// relative to its content, while element rects are relative to the window.
pub(crate) fn drawn<S: 'static>(rt: &Runtime<S>) -> Vec<Instance> {
    let nodes = rt.spatial_nodes();
    rt.instances()
        .iter()
        .map(|i| {
            let mut i = *i;
            if let (Some(kind), Some(node)) = (i.kind(), nodes.get(usize::from(i.spatial_id()))) {
                i.params[1] = kind.as_f32();
                i.rect[0] += node.offset[0];
                i.rect[1] += node.offset[1];
            }
            i
        })
        .collect()
}
