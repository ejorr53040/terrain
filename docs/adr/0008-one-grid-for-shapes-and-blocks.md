# One grid for Shapes and Blocks

The cube world and Blocks are to be joined, so both place things on one Grid model, kept in the `terrain-grid` crate with no Bevy or egui in it. A placed thing has a Footprint (the cells it takes up). A place is refused when the Footprint leaves the bounds or meets a taken cell, and a set of Footprints (a Template stamp) goes down all or nothing. Each app keeps its own rendering, Selection, grabbing and Library. Cells are always `(x, y, z)`: the Arena is bounded, and the Blocks Canvas is the unbounded `z = 0` layer.

A Block's size comes from its code, not from the user: one row per 8 lines, rounded up, and a Container is a header row plus its Stack. File blocks and Systems sit on cells, not free pixels. When a code move makes a file taller, the files below it in its column are pushed down rather than the move being refused. Shrinking a Block to its header row is view state.

## Considered options

- Code Blocks as Shapes in the 3D world now: one app, but it throws away the Blocks canvas and its tests before the shared rules exist. That stays the later step.
- Blocks borrows the cube world's ideas with no shared code: the two drift apart, and joining them later is a rewrite.
- The grid inside terrain-app or terrain-blocks: either app would compile the other's UI stack (bevy_egui alone once cost a 25-minute rebuild).
- Code Blocks the user can stretch to any size: the canvas would stop showing how big code really is. A display override can come later.

## Consequences

- ADR 0007 still holds: cells, pushes and shrink state are view state in the Sidecar and never touch code. Code objects have no physics.
- A code move never fails for layout reasons. A move that shrinks a file leaves a gap instead of pulling files up, so nothing jumps.
- Loose Shapes (moved by hand, off the grid) block every cell they reach into. A stretched Shape is still counted as one cell big.
