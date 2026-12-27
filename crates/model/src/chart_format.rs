//! Chart settings beyond the data: how an axis is scaled, what a series' labels say, its error
//! bars, and the points formatted on their own. The defaults are Excel's automatic settings.

use serde::{Deserialize, Serialize};

use crate::{Color, LineDash};

/// How one axis is scaled and numbered. `None` is automatic.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxisFormat {
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Distance between gridlines and labels.
    pub major: Option<f64>,
    pub minor: Option<f64>,
    /// A logarithmic scale of this base (2 to 1000).
    pub log_base: Option<f64>,
    /// Values, or categories, in reverse order.
    pub reversed: bool,
    /// Number format of the labels; `None` follows the source cells.
    pub number_format: Option<String>,
}

/// The formats of a chart's axes. `x` is the category axis, or the X values of a scatter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartAxes {
    pub x: AxisFormat,
    pub y: AxisFormat,
    /// The secondary value axis.
    pub y2: AxisFormat,
}

/// Where a data label sits against its point (`c:dLblPos`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LabelPosition {
    BestFit,
    Center,
    InsideEnd,
    InsideBase,
    OutsideEnd,
    Above,
    Below,
    Left,
    Right,
}

impl LabelPosition {
    const NAMES: [(LabelPosition, &'static str); 9] = [
        (LabelPosition::BestFit, "bestFit"),
        (LabelPosition::Center, "ctr"),
        (LabelPosition::InsideEnd, "inEnd"),
        (LabelPosition::InsideBase, "inBase"),
        (LabelPosition::OutsideEnd, "outEnd"),
        (LabelPosition::Above, "t"),
        (LabelPosition::Below, "b"),
        (LabelPosition::Left, "l"),
        (LabelPosition::Right, "r"),
    ];
    pub fn from_xml(s: &str) -> Option<Self> {
        Self::NAMES.iter().find(|(_, n)| *n == s).map(|(p, _)| *p)
    }
    pub fn xml(self) -> &'static str {
        Self::NAMES.iter().find(|(p, _)| *p == self).map_or("bestFit", |(_, n)| n)
    }
}

/// What a series' data labels say. With everything off the series has no labels, though other
/// series of the chart may.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataLabels {
    pub value: bool,
    /// Share of the pie or ring.
    pub percent: bool,
    pub category: bool,
    pub series_name: bool,
    /// Between the parts of a label; `None` is a comma and a space.
    pub separator: Option<String>,
    pub number_format: Option<String>,
    pub position: Option<LabelPosition>,
}

impl Default for DataLabels {
    fn default() -> Self {
        DataLabels { value: true, percent: false, category: false, series_name: false, separator: None, number_format: None, position: None }
    }
}

impl DataLabels {
    /// No labels.
    pub fn none() -> Self {
        DataLabels { value: false, ..Self::default() }
    }
    pub fn any(&self) -> bool {
        self.value || self.percent || self.category || self.series_name
    }
}

/// One point formatted on its own (`c:dPt`): a slice of another colour, or pulled out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointFormat {
    pub index: u32,
    pub color: Option<Color>,
    /// Distance a slice is pulled out, as a percentage of the pie's radius; `None` is the
    /// series' own ([`crate::Series::explosion`]).
    pub explosion: Option<u32>,
}

/// Which sides of a point an error bar covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorBarSides {
    #[default]
    Both,
    Plus,
    Minus,
}

/// How long the error bars are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ErrorAmount {
    Fixed(f64),
    /// Percentage of each value.
    Percentage(f64),
    /// This many standard deviations, about the mean of the series.
    StandardDeviation(f64),
    StandardError,
    /// A reference, or an array constant, for each side.
    Custom {
        plus: Option<String>,
        minus: Option<String>,
    },
}

impl Default for ErrorAmount {
    fn default() -> Self {
        ErrorAmount::Fixed(1.0)
    }
}

/// Error bars of a series (`c:errBars`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ErrorBars {
    /// Along the X values (scatter and bubble) instead of the values.
    pub horizontal: bool,
    pub sides: ErrorBarSides,
    pub amount: ErrorAmount,
    pub no_end_cap: bool,
    pub color: Option<Color>,
    /// Line width in points.
    pub width: Option<f32>,
    pub dash: Option<LineDash>,
}
