//! The Grid that Shapes and Blocks are placed on: cells, Footprints and
//! whether a place is free (ADR 0008). Knows nothing of Bevy or egui.

pub use glam::{IVec3, Vec3};

/// Cells of `cell` meters (or pixels) counted from `origin`; with `bounds`,
/// only cells `0..bounds` on each axis exist.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub origin: Vec3,
    pub cell: f32,
    pub bounds: Option<IVec3>,
}

/// The cells something takes up: a box from `at`, `size` cells along each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footprint {
    pub at: IVec3,
    pub size: IVec3,
}

impl Footprint {
    /// One cell.
    pub fn cell(at: IVec3) -> Self {
        Self {
            at,
            size: IVec3::ONE,
        }
    }

    pub fn overlaps(&self, other: &Footprint) -> bool {
        (self.at.cmplt(other.at + other.size) & other.at.cmplt(self.at + self.size)).all()
    }
}

impl Grid {
    /// The cell `at` is in, kept inside the bounds.
    pub fn cell_of(&self, at: Vec3) -> IVec3 {
        let cell = ((at - self.origin) / self.cell).floor().as_ivec3();
        match self.bounds {
            Some(n) => cell.clamp(IVec3::ZERO, n - IVec3::ONE),
            None => cell,
        }
    }

    /// The middle of a Footprint.
    pub fn middle_of(&self, f: Footprint) -> Vec3 {
        self.origin + (f.at.as_vec3() + f.size.as_vec3() / 2.0) * self.cell
    }

    /// The cells a one-cell solid centred anywhere at `at` reaches into, so
    /// a loose (unsnapped) shape still blocks the cells it overlaps.
    pub fn around(&self, at: Vec3) -> Footprint {
        // A cell counts when its middle is less than a cell away on every axis.
        let reach = 1.0 - 1e-3 / self.cell;
        let q = (at - self.origin) / self.cell - 0.5;
        let lo = (q - reach).floor().as_ivec3() + IVec3::ONE;
        let hi = (q + reach).ceil().as_ivec3() - IVec3::ONE;
        Footprint {
            at: lo,
            size: hi - lo + IVec3::ONE,
        }
    }

    /// Whether every Footprint is inside the bounds and clear of `taken`
    /// and of each other: all or nothing.
    pub fn fits_all(&self, fs: &[Footprint], taken: &[Footprint]) -> bool {
        let inside = |f: &Footprint| {
            self.bounds
                .is_none_or(|n| f.at.cmpge(IVec3::ZERO).all() && (f.at + f.size).cmple(n).all())
        };
        fs.iter().enumerate().all(|(i, f)| {
            inside(f)
                && !taken.iter().any(|t| t.overlaps(f))
                && !fs[..i].iter().any(|g| g.overlaps(f))
        })
    }

    /// The free place for a Footprint of `size` inside `within` whose middle
    /// is nearest `near`.
    pub fn nearest_free(
        &self,
        size: IVec3,
        near: Vec3,
        taken: &[Footprint],
        within: Footprint,
    ) -> Option<Footprint> {
        let last = within.at + within.size - size;
        (within.at.x..=last.x)
            .flat_map(|x| {
                (within.at.y..=last.y)
                    .flat_map(move |y| (within.at.z..=last.z).map(move |z| IVec3::new(x, y, z)))
            })
            .map(|at| Footprint { at, size })
            .filter(|f| self.fits_all(&[*f], taken))
            .min_by(|a, b| {
                self.middle_of(*a)
                    .distance(near)
                    .total_cmp(&self.middle_of(*b).distance(near))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arena() -> Grid {
        Grid {
            origin: Vec3::ZERO,
            cell: 1.0,
            bounds: Some(IVec3::splat(4)),
        }
    }

    #[test]
    fn a_loose_shape_blocks_every_cell_it_reaches_into() {
        let g = arena();
        assert_eq!(g.around(Vec3::splat(1.5)), Footprint::cell(IVec3::ONE));
        let straddling = g.around(Vec3::new(2.0, 1.5, 1.2));
        assert_eq!(
            straddling,
            Footprint {
                at: IVec3::new(1, 1, 0),
                size: IVec3::new(2, 1, 2)
            }
        );
    }

    #[test]
    fn a_place_is_refused_outside_the_bounds_or_on_taken_cells_or_on_itself() {
        let g = arena();
        let taken = [Footprint::cell(IVec3::ZERO)];
        assert!(g.fits_all(&[Footprint::cell(IVec3::ONE)], &taken));
        assert!(!g.fits_all(&[Footprint::cell(IVec3::ZERO)], &taken));
        assert!(!g.fits_all(&[Footprint::cell(IVec3::new(4, 0, 0))], &taken));
        let two_wide = Footprint {
            at: IVec3::new(3, 0, 0),
            size: IVec3::new(2, 1, 1),
        };
        assert!(!g.fits_all(&[two_wide], &[]), "pokes out of the bounds");
        let one = Footprint::cell(IVec3::splat(2));
        assert!(!g.fits_all(&[one, one], &[]));
        let open = Grid { bounds: None, ..g };
        assert!(open.fits_all(&[Footprint::cell(IVec3::new(-9, 40, 0))], &taken));
    }

    #[test]
    fn the_nearest_free_place_skips_taken_cells() {
        let g = arena();
        let all = Footprint {
            at: IVec3::ZERO,
            size: IVec3::splat(4),
        };
        let taken = [Footprint::cell(IVec3::ONE)];
        let got = g.nearest_free(IVec3::ONE, Vec3::new(1.5, 1.5, 1.6), &taken, all);
        assert_eq!(got, Some(Footprint::cell(IVec3::new(1, 1, 2))));
        let full: Vec<_> = (0..64)
            .map(|i| Footprint::cell(IVec3::new(i % 4, i / 4 % 4, i / 16)))
            .collect();
        assert_eq!(g.nearest_free(IVec3::ONE, Vec3::ZERO, &full, all), None);
    }

    #[test]
    fn cells_are_clamped_into_the_bounds_only_when_there_are_bounds() {
        let g = arena();
        assert_eq!(g.cell_of(Vec3::new(-3.0, 1.2, 9.0)), IVec3::new(0, 1, 3));
        let open = Grid { bounds: None, ..g };
        assert_eq!(
            open.cell_of(Vec3::new(-3.0, 1.2, 9.0)),
            IVec3::new(-3, 1, 9)
        );
        assert_eq!(g.middle_of(Footprint::cell(IVec3::ONE)), Vec3::splat(1.5));
    }
}
