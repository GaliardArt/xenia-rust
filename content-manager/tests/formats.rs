mod common;

use common::*;
use xenia_content::format::{ContentKind, CoreSupport, Format, identify};

fn code(path: &std::path::Path) -> &'static str {
    identify(path).unwrap_err().code()
}

#[test]
fn recognizes_a_disc_image_whatever_its_name() {
    let setup = Setup::new();
    let path = write(&setup.source(), "renamed.txt", &iso(1));
    let found = identify(&path).unwrap();
    assert_eq!(found.format, Format::Iso);
    assert_eq!(found.execution.title_id, TITLE);
    assert_eq!(found.execution.media_id, 0xAABB_CCDD);
    assert_eq!(
        (found.execution.disc_number, found.execution.disc_count),
        (1, 2)
    );
    assert_eq!(found.core_support(), CoreSupport::Supported);
}

#[test]
fn finds_the_game_partition_of_a_full_disc_dump() {
    let setup = Setup::new();
    let path = setup.source().join("full.iso");
    std::fs::create_dir_all(setup.source()).unwrap();
    // XGD3 offset; the space before it stays sparse.
    use std::io::{Seek, SeekFrom, Write};
    let mut file = std::fs::File::create(&path).unwrap();
    file.seek(SeekFrom::Start(0x0208_0000)).unwrap();
    file.write_all(&iso(1)).unwrap();
    drop(file);
    assert_eq!(identify(&path).unwrap().execution.title_id, TITLE);
}

#[test]
fn refuses_incomplete_and_foreign_files() {
    let setup = Setup::new();
    let folder = setup.source();
    let full = iso(1);
    assert_eq!(
        code(&write(&folder, "cut.iso", &full[..full.len() - 1])),
        "malformed"
    );
    assert_eq!(
        code(&write(&folder, "notes.iso", b"hello")),
        "unknown_format"
    );
    assert_eq!(code(&write(&folder, "empty", b"")), "unknown_format");
    let original = iso_with("default.xbe", b"XBEH", 1);
    assert_eq!(
        code(&write(&folder, "xbox1.iso", &original)),
        "unknown_format"
    );
    let other = iso_with("readme.txt", b"text", 1);
    assert_eq!(code(&write(&folder, "data.iso", &other)), "malformed");
    assert_eq!(code(&folder.join("nothing")), "not_found");
}

#[test]
fn damaged_headers_are_errors_not_panics() {
    let setup = Setup::new();
    let samples = [
        iso(1),
        xex(TITLE, 1, 1),
        package(0xD_0000, "Arcade", None),
        package(0x7000, "God", Some(3)),
    ];
    for sample in samples {
        // Overwrite each header field in turn with extreme values.
        let fields = (0..0x400)
            .step_by(4)
            .chain((32 * 2048..32 * 2048 + 32).step_by(4))
            .chain((34 * 2048..34 * 2048 + 64).step_by(4));
        for at in fields.filter(|at| at + 4 <= sample.len()) {
            let mut bytes = sample.clone();
            bytes[at..at + 4].fill(0xFF);
            let _ = identify(&write(&setup.source(), "fuzz", &bytes));
        }
    }
}

#[test]
fn reads_package_metadata() {
    let setup = Setup::new();
    let path = write(
        &setup.source(),
        "arcade",
        &package(0xD_0000, "Jogo Ação", None),
    );
    let found = identify(&path).unwrap();
    assert_eq!(found.format, Format::Stfs);
    assert_eq!(found.kind, ContentKind::Game);
    assert_eq!(found.title.as_deref(), Some("Jogo Ação"));
    assert_eq!(found.icon.as_deref(), Some(PNG));

    let path = write(&setup.source(), "dlc", &package(0x2, "Extra", None));
    assert_eq!(
        identify(&path).unwrap().core_support(),
        CoreSupport::NotATitle
    );
}

#[test]
fn games_on_demand_needs_all_its_data_files() {
    let setup = Setup::new();
    let header = write_god(&setup.source());
    let found = identify(&header).unwrap();
    assert_eq!(found.format, Format::God);
    assert_eq!(found.files.len(), 4);
    assert_eq!(found.size, 0xE000 + 5000 + 5000 + 700);
    assert_eq!(found.core_support(), CoreSupport::UnsupportedFormat);

    let data = setup.source().join("ABCDEF.data");
    std::fs::write(data.join("Data0001"), [2; 4999]).unwrap();
    assert_eq!(code(&header), "malformed");
    std::fs::remove_file(data.join("Data0001")).unwrap();
    assert_eq!(code(&header), "malformed");
}
