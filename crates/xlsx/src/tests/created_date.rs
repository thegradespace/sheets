//! The date a workbook was first made survives a save.

use crate::{read_xlsx, write_xlsx};
use gridcraft_model::Workbook;

#[test]
fn the_creation_date_is_kept() {
    let mut wb = Workbook::new();
    wb.props.created = "2024-03-04T09:30:00Z".to_owned();
    let bytes = write_xlsx(&wb).unwrap();
    let (back, _) = read_xlsx(&bytes).unwrap();
    assert_eq!(back.props.created, "2024-03-04T09:30:00Z");
}

#[test]
fn a_creation_date_that_is_not_one_is_left_out() {
    let mut wb = Workbook::new();
    wb.props.created = "last Tuesday".to_owned();
    let bytes = write_xlsx(&wb).unwrap();
    assert_eq!(read_xlsx(&bytes).unwrap().0.props.created, "");
}
