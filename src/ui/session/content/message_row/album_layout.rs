/// A media item size, in pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PhysicalSize {
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// The position and size of a media item within the album grid, in pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rect {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// The computed layout of a whole album.
#[derive(Debug)]
pub(crate) struct AlbumLayout {
    pub(crate) rects: Vec<Rect>,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// Items wider than this ratio are laid out with the complex layouter.
const WIDE_COMPLEX_RATIO: f64 = 2.0;
/// Ratios are clamped to these bounds by the complex layouter to avoid
/// degenerate tiles.
const COMPLEX_MAX_RATIO: f64 = 2.75;
const COMPLEX_MIN_RATIO: f64 = 0.6667;
/// The average ratio above which the complex layouter clamps ratios from 1
/// upwards instead of downwards.
const COMPLEX_WIDE_AVERAGE_RATIO: f64 = 1.1;
/// The maximum number of items on a row of the complex layouter.
const COMPLEX_MAX_LINE_COUNT: usize = 3;
/// The middle row may hold one more item in narrow albums.
const COMPLEX_MAX_MIDDLE_LINE_COUNT: usize = 4;
/// The ratio thresholds that classify an item as narrow, square or wide.
const NARROW_RATIO: f64 = 0.8;
const WIDE_RATIO: f64 = 1.2;
/// Tolerance used when checking that a computed rect stays in the box.
const EPSILON: f64 = 0.01;

/// Defines whether an item is narrower, wider or roughly square.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proportion {
    Narrow,
    Square,
    Wide,
}

/// Computes the layout of an album from the sizes of its items.
///
/// The layout follows Telegram's album rules: albums of two to four items
/// use a dedicated arrangement that preserves the media aspect ratios and
/// gives the first item a larger tile, while larger albums (or albums with
/// very wide items) use a balanced grid of rows. The whole album is fitted
/// inside the given box, so its height never exceeds `max_height`.
pub(crate) fn calculate_album_grid(
    sizes: &[PhysicalSize],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> AlbumLayout {
    let n = sizes.len();
    if n == 0 {
        return AlbumLayout {
            rects: Vec::new(),
            width: 0.0,
            height: 0.0,
        };
    }

    let ratios: Vec<f64> = sizes
        .iter()
        .map(|size| {
            if size.width > 0.0 && size.height > 0.0 {
                (size.width / size.height).clamp(1e-3, 1e3)
            } else {
                1.0
            }
        })
        .collect();

    if n == 1 {
        let ratio = ratios[0];
        let width = max_width.min(max_height * ratio);
        let height = width / ratio;
        return finish(vec![Rect {
            x: 0.0,
            y: 0.0,
            width: width.round(),
            height: height.round(),
        }]);
    }

    if n <= 4 && ratios.iter().all(|&ratio| ratio <= WIDE_COMPLEX_RATIO) {
        let proportions: Vec<Proportion> = ratios
            .iter()
            .map(|&ratio| {
                if ratio > WIDE_RATIO {
                    Proportion::Wide
                } else if ratio < NARROW_RATIO {
                    Proportion::Narrow
                } else {
                    Proportion::Square
                }
            })
            .collect();
        let average_ratio = ratios.iter().sum::<f64>() / n as f64;
        let max_size_ratio = max_width / max_height;

        let simple = match n {
            2 => layout_two(
                &ratios,
                &proportions,
                average_ratio,
                max_size_ratio,
                max_width,
                max_height,
                min_tile_width,
                spacing,
            ),
            3 => layout_three(
                &ratios,
                &proportions,
                max_width,
                max_height,
                min_tile_width,
                spacing,
            ),
            _ => layout_four(
                &ratios,
                &proportions,
                max_width,
                max_height,
                min_tile_width,
                spacing,
            ),
        };

        if is_valid(&simple, max_width, max_height) {
            return finish(simple);
        }
    }

    finish(layout_complex(
        &ratios,
        max_width,
        max_height,
        min_tile_width,
        spacing,
    ))
}

#[allow(clippy::too_many_arguments)]
fn layout_two(
    ratios: &[f64],
    proportions: &[Proportion],
    average_ratio: f64,
    max_size_ratio: f64,
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    let both_wide = proportions[0] == Proportion::Wide && proportions[1] == Proportion::Wide;
    let both_square =
        proportions[0] == Proportion::Square && proportions[1] == Proportion::Square;

    if both_wide
        && average_ratio > 1.4 * max_size_ratio
        && (ratios[1] - ratios[0]).abs() < 0.2
    {
        layout_two_top_bottom(ratios, max_width, max_height, spacing)
    } else if both_wide || both_square {
        layout_two_left_right_equal(ratios, max_width, max_height, spacing)
    } else {
        layout_two_left_right(ratios, max_width, max_height, min_tile_width, spacing)
    }
}

fn layout_two_top_bottom(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    spacing: f64,
) -> Vec<Rect> {
    let width = max_width;
    let height = (width / ratios[0])
        .min(width / ratios[1])
        .min((max_height - spacing) / 2.0)
        .round();

    vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        Rect {
            x: 0.0,
            y: height + spacing,
            width,
            height,
        },
    ]
}

fn layout_two_left_right_equal(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    spacing: f64,
) -> Vec<Rect> {
    let width = ((max_width - spacing) / 2.0).round();
    let height = (width / ratios[0])
        .min(width / ratios[1])
        .min(max_height)
        .round();

    vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        Rect {
            x: width + spacing,
            y: 0.0,
            width,
            height,
        },
    ]
}

fn layout_two_left_right(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    let available_width = max_width - spacing;
    let minimal_width = (min_tile_width * 1.5).round();
    let second_width = ((available_width * 0.4)
        .max(available_width / ratios[0] / (1.0 / ratios[0] + 1.0 / ratios[1])))
    .round()
    .min(available_width - minimal_width);
    let first_width = max_width - second_width - spacing;
    let height = max_height
        .min((first_width / ratios[0]).min(second_width / ratios[1]).round());

    vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: first_width,
            height,
        },
        Rect {
            x: first_width + spacing,
            y: 0.0,
            width: second_width,
            height,
        },
    ]
}

fn layout_three(
    ratios: &[f64],
    proportions: &[Proportion],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    if proportions[0] == Proportion::Narrow {
        layout_three_left_and_other(ratios, max_width, max_height, min_tile_width, spacing)
    } else {
        layout_three_top_and_other(ratios, max_width, max_height, spacing)
    }
}

fn layout_three_left_and_other(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    let first_height = max_height;
    let third_height = ((max_height - spacing) / 2.0)
        .min(ratios[1] * (max_width - spacing) / (ratios[2] + ratios[1]))
        .round();
    let second_height = first_height - third_height - spacing;
    let right_width = min_tile_width.max(
        ((max_width - spacing) / 2.0)
            .min(
                (third_height * ratios[2])
                    .min(second_height * ratios[1]),
            )
            .round(),
    );
    let left_width = (first_height * ratios[0])
        .round()
        .min(max_width - spacing - right_width);

    vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: left_width,
            height: first_height,
        },
        Rect {
            x: left_width + spacing,
            y: 0.0,
            width: right_width,
            height: second_height,
        },
        Rect {
            x: left_width + spacing,
            y: second_height + spacing,
            width: right_width,
            height: third_height,
        },
    ]
}

fn layout_three_top_and_other(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    spacing: f64,
) -> Vec<Rect> {
    let first_width = max_width;
    let first_height = (first_width / ratios[0])
        .min((max_height - spacing) * 0.66)
        .round();
    let second_width = ((max_width - spacing) / 2.0).round();
    let second_height = (max_height - first_height - spacing)
        .min((second_width / ratios[1]).min(second_width / ratios[2]).round());
    let third_width = first_width - second_width - spacing;

    vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: first_width,
            height: first_height,
        },
        Rect {
            x: 0.0,
            y: first_height + spacing,
            width: second_width,
            height: second_height,
        },
        Rect {
            x: second_width + spacing,
            y: first_height + spacing,
            width: third_width,
            height: second_height,
        },
    ]
}

fn layout_four(
    ratios: &[f64],
    proportions: &[Proportion],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    if proportions[0] == Proportion::Wide {
        layout_four_top_and_other(ratios, max_width, max_height, min_tile_width, spacing)
    } else {
        layout_four_left_and_other(ratios, max_width, max_height, min_tile_width, spacing)
    }
}

fn layout_four_top_and_other(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    let width = max_width;
    let h0 = (width / ratios[0])
        .min((max_height - spacing) * 0.66)
        .round();
    let h = ((max_width - 2.0 * spacing) / (ratios[1] + ratios[2] + ratios[3])).round();
    let w0 = min_tile_width.max(
        ((max_width - 2.0 * spacing) * 0.4)
            .min(h * ratios[1])
            .round(),
    );
    let w2 = min_tile_width
        .max((max_width - 2.0 * spacing) * 0.33)
        .max(h * ratios[3])
        .round();
    let w1 = width - w0 - w2 - 2.0 * spacing;
    let h1 = (max_height - h0 - spacing).min(h);

    vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width,
            height: h0,
        },
        Rect {
            x: 0.0,
            y: h0 + spacing,
            width: w0,
            height: h1,
        },
        Rect {
            x: w0 + spacing,
            y: h0 + spacing,
            width: w1,
            height: h1,
        },
        Rect {
            x: w0 + spacing + w1 + spacing,
            y: h0 + spacing,
            width: w2,
            height: h1,
        },
    ]
}

fn layout_four_left_and_other(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    let height = max_height;
    let w0 = (height * ratios[0])
        .min((max_width - spacing) * 0.6)
        .round();
    let w = ((max_height - 2.0 * spacing)
        / (1.0 / ratios[1] + 1.0 / ratios[2] + 1.0 / ratios[3]))
        .round();
    let h0 = (w / ratios[1]).round();
    let h1 = (w / ratios[2]).round();
    let h2 = height - h0 - h1 - 2.0 * spacing;
    let w1 = min_tile_width.max((max_width - w0 - spacing).min(w));

    vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: w0,
            height,
        },
        Rect {
            x: w0 + spacing,
            y: 0.0,
            width: w1,
            height: h0,
        },
        Rect {
            x: w0 + spacing,
            y: h0 + spacing,
            width: w1,
            height: h1,
        },
        Rect {
            x: w0 + spacing,
            y: h0 + h1 + 2.0 * spacing,
            width: w1,
            height: h2,
        },
    ]
}

/// The arrangement of rows chosen by the complex layouter.
#[derive(Debug)]
struct Attempt {
    line_counts: Vec<usize>,
    heights: Vec<f64>,
}

fn layout_complex(
    ratios: &[f64],
    max_width: f64,
    max_height: f64,
    min_tile_width: f64,
    spacing: f64,
) -> Vec<Rect> {
    let average_ratio = ratios.iter().sum::<f64>() / ratios.len() as f64;
    let clamped_ratios: Vec<f64> = ratios
        .iter()
        .map(|&ratio| {
            if average_ratio > COMPLEX_WIDE_AVERAGE_RATIO {
                ratio.clamp(1.0, COMPLEX_MAX_RATIO)
            } else {
                ratio.clamp(COMPLEX_MIN_RATIO, 1.0)
            }
        })
        .collect();

    let mut attempts = Vec::new();
    let push_attempt = |line_counts: Vec<usize>, attempts: &mut Vec<Attempt>| {
        let mut heights = Vec::with_capacity(line_counts.len());
        let mut offset = 0;
        for &count in &line_counts {
            let sum = clamped_ratios[offset..offset + count].iter().sum::<f64>();
            let available = max_width - (count as f64 - 1.0) * spacing;
            heights.push(available / sum);
            offset += count;
        }
        attempts.push(Attempt {
            line_counts,
            heights,
        });
    };

    let n = clamped_ratios.len();
    if n <= 4 * COMPLEX_MAX_LINE_COUNT {
        // Two rows.
        for first in 1..n {
            let second = n - first;
            if first > COMPLEX_MAX_LINE_COUNT || second > COMPLEX_MAX_LINE_COUNT {
                continue;
            }
            push_attempt(vec![first, second], &mut attempts);
        }

        // Three rows.
        let middle_limit = if average_ratio < 0.85 {
            COMPLEX_MAX_MIDDLE_LINE_COUNT
        } else {
            COMPLEX_MAX_LINE_COUNT
        };
        for first in 1..n.saturating_sub(1) {
            for second in 1..n - first {
                let third = n - first - second;
                if first > COMPLEX_MAX_LINE_COUNT || second > middle_limit || third > COMPLEX_MAX_LINE_COUNT
                {
                    continue;
                }
                push_attempt(vec![first, second, third], &mut attempts);
            }
        }

        // Four rows.
        for first in 1..n.saturating_sub(2) {
            for second in 1..n - first - 1 {
                for third in 1..n - first - second {
                    let fourth = n - first - second - third;
                    if first > COMPLEX_MAX_LINE_COUNT
                        || second > COMPLEX_MAX_LINE_COUNT
                        || third > COMPLEX_MAX_LINE_COUNT
                        || fourth > COMPLEX_MAX_LINE_COUNT
                    {
                        continue;
                    }
                    push_attempt(vec![first, second, third, fourth], &mut attempts);
                }
            }
        }
    }

    // Guard against albums larger than the four-row layouter handles.
    if attempts.is_empty() {
        let mut line_counts = Vec::new();
        let mut remaining = n;
        while remaining > 0 {
            let count = remaining.min(COMPLEX_MAX_LINE_COUNT);
            line_counts.push(count);
            remaining -= count;
        }
        push_attempt(line_counts, &mut attempts);
    }

    let mut optimal: Option<(&Attempt, f64)> = None;
    for attempt in &attempts {
        let line_count = attempt.line_counts.len();
        let total_height = attempt.heights.iter().sum::<f64>()
            + spacing * (line_count.saturating_sub(1) as f64);
        let min_line_height = attempt
            .heights
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let short_penalty = if min_line_height < min_tile_width {
            1.5
        } else {
            1.0
        };
        let increasing_penalty = if attempt
            .line_counts
            .windows(2)
            .any(|pair| pair[0] > pair[1])
        {
            1.5
        } else {
            1.0
        };
        let diff = (total_height - max_height).abs() * short_penalty * increasing_penalty;

        if optimal.is_none_or(|(_, optimal_diff)| diff < optimal_diff) {
            optimal = Some((attempt, diff));
        }
    }

    let Some((optimal, _)) = optimal else {
        return Vec::new();
    };

    let mut rects = Vec::with_capacity(n);
    let mut index = 0;
    let mut y = 0.0;
    for (row, &count) in optimal.line_counts.iter().enumerate() {
        let line_height = optimal.heights[row];
        let height = line_height.round();
        let mut x = 0.0;

        for col in 0..count {
            let ratio = clamped_ratios[index];
            let width = if col + 1 == count {
                max_width - x
            } else {
                (ratio * line_height).round()
            };
            rects.push(Rect {
                x,
                y,
                width,
                height,
            });
            x += width + spacing;
            index += 1;
        }
        y += height + spacing;
    }

    fit_to_box(&mut rects, max_width, max_height);
    rects
}

/// Scales the rects of a layout down uniformly when it exceeds the box.
fn fit_to_box(rects: &mut [Rect], max_width: f64, max_height: f64) {
    let Some((width, height)) = bounds(rects) else {
        return;
    };

    let factor = (max_width / width)
        .min(max_height / height)
        .min(1.0);
    if factor >= 1.0 {
        return;
    }

    for rect in rects {
        let left = (rect.x * factor).round();
        let right = ((rect.x + rect.width) * factor).round();
        let top = (rect.y * factor).round();
        let bottom = ((rect.y + rect.height) * factor).round();

        rect.x = left;
        rect.y = top;
        rect.width = (right - left).max(1.0);
        rect.height = (bottom - top).max(1.0);
    }
}

/// Whether the rects are non-empty and fit inside the given box.
fn is_valid(rects: &[Rect], max_width: f64, max_height: f64) -> bool {
    if rects.is_empty() {
        return false;
    }
    rects.iter().all(|rect| {
        rect.x >= -EPSILON
            && rect.y >= -EPSILON
            && rect.width > EPSILON
            && rect.height > EPSILON
            && rect.x + rect.width <= max_width + EPSILON
            && rect.y + rect.height <= max_height + EPSILON
    })
}

fn bounds(rects: &[Rect]) -> Option<(f64, f64)> {
    let mut width = 0.0_f64;
    let mut height = 0.0_f64;
    for rect in rects {
        width = width.max(rect.x + rect.width);
        height = height.max(rect.y + rect.height);
    }
    Some((width, height))
}

fn finish(rects: Vec<Rect>) -> AlbumLayout {
    let (width, height) = bounds(&rects).unwrap_or_default();
    AlbumLayout {
        rects,
        width,
        height,
    }
}
