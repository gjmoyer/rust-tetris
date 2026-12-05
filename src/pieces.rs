// pieces.rs — Tetromino definitions, SRS rotation states, and wall-kick tables.
//
// Coordinate system: x increases to the right, y increases DOWNWARD (screen
// space). Each piece lives in a bounding box (I=4x4, O=2x2, others=3x3); the
// `cells` offsets are relative to the piece's top-left box position.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum PieceType {
    I,
    O,
    T,
    S,
    Z,
    J,
    L,
}

pub const ALL_PIECES: [PieceType; 7] = [
    PieceType::I,
    PieceType::O,
    PieceType::T,
    PieceType::S,
    PieceType::Z,
    PieceType::J,
    PieceType::L,
];

impl PieceType {
    /// Bounding-box size for this piece.
    pub const fn box_size(self) -> usize {
        match self {
            PieceType::I => 4,
            PieceType::O => 2,
            _ => 3,
        }
    }

    /// Index used for color lookup (0..6).
    pub const fn color_index(self) -> usize {
        match self {
            PieceType::I => 0,
            PieceType::O => 1,
            PieceType::T => 2,
            PieceType::S => 3,
            PieceType::Z => 4,
            PieceType::J => 5,
            PieceType::L => 6,
        }
    }

    /// The four occupied cells for a given rotation state (0=spawn,1=R,2=2,3=L),
    /// as (x, y) offsets within the bounding box.
    pub const fn cells(self, rot: u8) -> [(i32, i32); 4] {
        let r = rot % 4;
        match self {
            PieceType::I => match r {
                0 => [(0, 1), (1, 1), (2, 1), (3, 1)],
                1 => [(2, 0), (2, 1), (2, 2), (2, 3)],
                2 => [(0, 2), (1, 2), (2, 2), (3, 2)],
                _ => [(1, 0), (1, 1), (1, 2), (1, 3)],
            },
            PieceType::O => [(0, 0), (1, 0), (0, 1), (1, 1)],
            PieceType::T => match r {
                0 => [(1, 0), (0, 1), (1, 1), (2, 1)],
                1 => [(1, 0), (1, 1), (2, 1), (1, 2)],
                2 => [(0, 1), (1, 1), (2, 1), (1, 2)],
                _ => [(1, 0), (0, 1), (1, 1), (1, 2)],
            },
            PieceType::S => match r {
                0 => [(1, 0), (2, 0), (0, 1), (1, 1)],
                1 => [(1, 0), (1, 1), (2, 1), (2, 2)],
                2 => [(1, 1), (2, 1), (0, 2), (1, 2)],
                _ => [(0, 0), (0, 1), (1, 1), (1, 2)],
            },
            PieceType::Z => match r {
                0 => [(0, 0), (1, 0), (1, 1), (2, 1)],
                1 => [(2, 0), (1, 1), (2, 1), (1, 2)],
                2 => [(0, 1), (1, 1), (1, 2), (2, 2)],
                _ => [(1, 0), (0, 1), (1, 1), (0, 2)],
            },
            PieceType::J => match r {
                0 => [(0, 0), (0, 1), (1, 1), (2, 1)],
                1 => [(1, 0), (2, 0), (1, 1), (1, 2)],
                2 => [(0, 1), (1, 1), (2, 1), (2, 2)],
                _ => [(1, 0), (1, 1), (0, 2), (1, 2)],
            },
            PieceType::L => match r {
                0 => [(2, 0), (0, 1), (1, 1), (2, 1)],
                1 => [(1, 0), (1, 1), (1, 2), (2, 2)],
                2 => [(0, 1), (1, 1), (2, 1), (0, 2)],
                _ => [(0, 0), (1, 0), (1, 1), (1, 2)],
            },
        }
    }
}

// Wall-kick tables are indexed [from][to] with rotation states
// 0=spawn, 1=R, 2=2, 3=L. Offsets use the SRS convention where +y is UP;
// callers flip y when applying them in screen space. Only the 8 legal
// transitions are populated; the rest are single (0,0) no-ops.
//
// Reference (Tetris wiki, "SRS" page):
//   J/L/S/T/Z:
//     0->R (0,0)(-1,0)(-1,+1)(0,-2)(-1,-2)   R->0 (0,0)(+1,0)(+1,-1)(0,+2)(+1,+2)
//     R->2 (0,0)(+1,0)(+1,-1)(0,+2)(+1,+2)   2->R (0,0)(-1,0)(-1,+1)(0,-2)(-1,-2)
//     2->L (0,0)(+1,0)(+1,+1)(0,-2)(+1,-2)   L->2 (0,0)(-1,0)(-1,-1)(0,+2)(-1,+2)
//     L->0 (0,0)(-1,0)(-1,-1)(0,+2)(-1,+2)   0->L (0,0)(+1,0)(+1,+1)(0,-2)(+1,-2)
//   I:
//     0->R (0,0)(-2,0)(+1,0)(-2,-1)(+1,+2)   R->0 (0,0)(+2,0)(-1,0)(+2,+1)(-1,-2)
//     R->2 (0,0)(-1,0)(+2,0)(-1,+2)(+2,-1)   2->R (0,0)(+1,0)(-2,0)(+1,-2)(-2,+1)
//     2->L (0,0)(+2,0)(-1,0)(+2,+1)(-1,-2)   L->2 (0,0)(-2,0)(+1,0)(-2,-1)(+1,+2)
//     L->0 (0,0)(+1,0)(-2,0)(+1,-2)(-2,+1)   0->L (0,0)(-1,0)(+2,0)(-1,+2)(+2,-1)

const NO_KICK: [(i32, i32); 5] = [(0, 0), (0, 0), (0, 0), (0, 0), (0, 0)];

#[rustfmt::skip]
const KICKS_JLSTZ: [[[(i32, i32); 5]; 4]; 4] = [
    // from = 0 (spawn)
    [
        NO_KICK,                                             // 0->0 unused
        [(0, 0), (-1, 0), (-1, 1), (0, -2), (-1, -2)],       // 0->R
        NO_KICK,                                             // 0->2 unused
        [(0, 0), (1, 0), (1, 1), (0, -2), (1, -2)],          // 0->L
    ],
    // from = 1 (R)
    [
        [(0, 0), (1, 0), (1, -1), (0, 2), (1, 2)],           // R->0
        NO_KICK,                                             // R->R unused
        [(0, 0), (1, 0), (1, -1), (0, 2), (1, 2)],           // R->2
        NO_KICK,                                             // R->L unused
    ],
    // from = 2
    [
        NO_KICK,                                             // 2->0 unused
        [(0, 0), (-1, 0), (-1, 1), (0, -2), (-1, -2)],       // 2->R
        NO_KICK,                                             // 2->2 unused
        [(0, 0), (1, 0), (1, 1), (0, -2), (1, -2)],          // 2->L
    ],
    // from = 3 (L)
    [
        [(0, 0), (-1, 0), (-1, -1), (0, 2), (-1, 2)],        // L->0
        NO_KICK,                                             // L->R unused
        [(0, 0), (-1, 0), (-1, -1), (0, 2), (-1, 2)],        // L->2
        NO_KICK,                                             // L->L unused
    ],
];

#[rustfmt::skip]
const KICKS_I: [[[(i32, i32); 5]; 4]; 4] = [
    // from = 0 (spawn)
    [
        NO_KICK,                                             // 0->0 unused
        [(0, 0), (-2, 0), (1, 0), (-2, -1), (1, 2)],         // 0->R
        NO_KICK,                                             // 0->2 unused
        [(0, 0), (-1, 0), (2, 0), (-1, 2), (2, -1)],         // 0->L
    ],
    // from = 1 (R)
    [
        [(0, 0), (2, 0), (-1, 0), (2, 1), (-1, -2)],         // R->0
        NO_KICK,                                             // R->R unused
        [(0, 0), (-1, 0), (2, 0), (-1, 2), (2, -1)],         // R->2
        NO_KICK,                                             // R->L unused
    ],
    // from = 2
    [
        NO_KICK,                                             // 2->0 unused
        [(0, 0), (1, 0), (-2, 0), (1, -2), (-2, 1)],         // 2->R
        NO_KICK,                                             // 2->2 unused
        [(0, 0), (2, 0), (-1, 0), (2, 1), (-1, -2)],         // 2->L
    ],
    // from = 3 (L)
    [
        [(0, 0), (1, 0), (-2, 0), (1, -2), (-2, 1)],         // L->0
        NO_KICK,                                             // L->R unused
        [(0, 0), (-2, 0), (1, 0), (-2, -1), (1, 2)],         // L->2
        NO_KICK,                                             // L->L unused
    ],
];

/// Return the wall-kick offsets to try for a rotation from `from` to `to`.
/// Offsets use SRS convention (+y = up). The O piece never kicks.
pub fn kicks(kind: PieceType, from: u8, to: u8) -> &'static [(i32, i32)] {
    if kind == PieceType::O {
        return &[(0, 0)];
    }
    let table = if kind == PieceType::I {
        &KICKS_I
    } else {
        &KICKS_JLSTZ
    };
    &table[(from % 4) as usize][(to % 4) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_piece_has_four_cells_in_every_rotation() {
        for &p in ALL_PIECES.iter() {
            for r in 0..4 {
                assert_eq!(p.cells(r).len(), 4);
            }
        }
    }

    #[test]
    fn cells_stay_within_bounding_box() {
        for &p in ALL_PIECES.iter() {
            let size = p.box_size() as i32;
            for r in 0..4 {
                for &(x, y) in p.cells(r).iter() {
                    assert!(x >= 0 && x < size, "x out of box: {:?} rot {}", p, r);
                    assert!(y >= 0 && y < size, "y out of box: {:?} rot {}", p, r);
                }
            }
        }
    }

    #[test]
    fn o_piece_does_not_kick() {
        assert_eq!(kicks(PieceType::O, 0, 1), [(0, 0)]);
    }

    #[test]
    fn first_kick_is_always_identity() {
        for &p in ALL_PIECES.iter() {
            for from in 0..4 {
                for to in 0..4 {
                    if from == to {
                        continue;
                    }
                    // Only legal transitions have data; identity kick is first.
                    let k = kicks(p, from, to);
                    assert_eq!(k[0], (0, 0));
                }
            }
        }
    }

    #[test]
    fn known_jlstz_kick_values() {
        // 0->R second kick should be (-1, 0) in SRS coords.
        assert_eq!(kicks(PieceType::T, 0, 1)[1], (-1, 0));
        // R->2 second kick should be (+1, 0).
        assert_eq!(kicks(PieceType::T, 1, 2)[1], (1, 0));
        // 2->L second kick should be (+1, 0).
        assert_eq!(kicks(PieceType::T, 2, 3)[1], (1, 0));
        // L->0 second kick should be (-1, 0).
        assert_eq!(kicks(PieceType::T, 3, 0)[1], (-1, 0));
    }

    #[test]
    fn known_i_kick_values() {
        // 0->R second kick should be (-2, 0).
        assert_eq!(kicks(PieceType::I, 0, 1)[1], (-2, 0));
        // R->0 second kick should be (+2, 0).
        assert_eq!(kicks(PieceType::I, 1, 0)[1], (2, 0));
        // L->0 second kick should be (+1, 0).
        assert_eq!(kicks(PieceType::I, 3, 0)[1], (1, 0));
    }
}
