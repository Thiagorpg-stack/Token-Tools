use flate2::{write::ZlibEncoder, Compression};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use lopdf::{dictionary, Document, Object, Stream};
use std::io::{Cursor, Write};
use std::sync::atomic::AtomicBool;
use tokentool_core::OutputImageFormat;
use tokentool_pdf::PdfDocumentHandle;

fn make_jpeg_bytes(w: u32, h: u32, color: [u8; 3]) -> Vec<u8> {
    let img = RgbImage::from_pixel(w, h, Rgb(color));
    let mut cur = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(img)
        .write_to(&mut cur, ImageFormat::Jpeg)
        .expect("encode jpeg");
    cur.into_inner()
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn build_synthetic_pdf(path: &std::path::Path) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    // 1. 64x64 JPEG RGB image (will appear on both page 1 and page 2 to test MD5 dedup)
    let jpg_bytes = make_jpeg_bytes(64, 64, [200, 50, 40]);
    let img_jpg_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 64,
            "Height" => 64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        jpg_bytes,
    ));

    // 2. 48x48 Flate RGB image with SMask (left half transparent, right half opaque)
    let mut rgb_raw = Vec::with_capacity(48 * 48 * 3);
    let mut smask_raw = Vec::with_capacity(48 * 48);
    for _y in 0..48 {
        for x in 0..48 {
            rgb_raw.extend_from_slice(&[30, 180, 90]);
            smask_raw.push(if x < 24 { 0 } else { 255 });
        }
    }
    let smask_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 48,
            "Height" => 48,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        zlib_compress(&smask_raw),
    ));
    let img_flate_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 48,
            "Height" => 48,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
            "SMask" => smask_id,
        },
        zlib_compress(&rgb_raw),
    ));

    // 3. Nested Form XObject containing a 40x40 Grayscale image
    let gray_raw = vec![128u8; 40 * 40];
    let img_gray_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 40,
            "Height" => 40,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        zlib_compress(&gray_raw),
    ));
    let form_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 40.into(), 40.into()],
            "Resources" => dictionary! {
                "XObject" => dictionary! {
                    "ImNested" => img_gray_id,
                }
            },
        },
        Vec::new(),
    ));

    // 4. Annotation Appearance Stream containing a 36x36 JPEG image
    let annot_jpg = make_jpeg_bytes(36, 36, [40, 80, 220]);
    let annot_img_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 36,
            "Height" => 36,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        annot_jpg,
    ));
    let ap_n_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 36.into(), 36.into()],
            "Resources" => dictionary! {
                "XObject" => dictionary! {
                    "ImAnnot" => annot_img_id,
                }
            },
        },
        Vec::new(),
    ));
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Stamp",
        "AP" => dictionary! {
            "N" => ap_n_id,
        },
    });

    // 5. Tiny 8x8 icon on page 2 (must be filtered out when min_dimension=32)
    let tiny_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 8,
            "Height" => 8,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
        },
        vec![200u8; 64],
    ));

    // Duplicate of img_jpg_id on page 2 (different ObjectId, identical raw bytes -> MD5 dedup!)
    let img_jpg_dup_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 64,
            "Height" => 64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        make_jpeg_bytes(64, 64, [200, 50, 40]),
    ));

    let page1_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Annots" => vec![annot_id.into()],
        "Resources" => dictionary! {
            "XObject" => dictionary! {
                "ImJpg" => img_jpg_id,
                "ImFlate" => img_flate_id,
                "Fm1" => form_id,
            },
        },
    });

    let page2_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! {
            "XObject" => dictionary! {
                "ImDup" => img_jpg_dup_id,
                "ImTiny" => tiny_id,
            },
        },
    });

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page1_id.into(), page2_id.into()],
            "Count" => 2,
        }),
    );

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save synthetic pdf");
}

#[test]
fn test_pdf_recursive_extraction_smask_dedup_and_render() {
    let tmp_dir = std::env::temp_dir().join("tokentool_rs_pdf_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let pdf_path = tmp_dir.join("synthetic.pdf");
    build_synthetic_pdf(&pdf_path);

    let handle = PdfDocumentHandle::open(&pdf_path).expect("open synthetic pdf");
    assert_eq!(handle.page_count(), 2);

    let cancel = AtomicBool::new(false);
    let page1_imgs = handle.extract_page_images(0, &cancel).expect("extract p1");
    // Expect 4 images on page 1: Annotation JPEG (36x36), JPEG (64x64), Flate+SMask (48x48), Form Gray (40x40)
    assert_eq!(page1_imgs.len(), 4, "expected 4 images on page 1");

    let smask_img = page1_imgs
        .iter()
        .find(|i| i.width == 48 && i.height == 48)
        .expect("48x48 SMask image must be extracted");
    assert_eq!(smask_img.image.get_pixel(5, 5)[3], 0, "left half should be transparent via SMask");
    assert_eq!(smask_img.image.get_pixel(40, 5)[3], 255, "right half should be opaque via SMask");

    // Fallback (or PDFium) page render must succeed cleanly
    let rendered = handle.render_page(0, 144.0).expect("render page 0");
    assert!(rendered.image.width() >= 64 && rendered.image.height() >= 64);

    // Save all images with min_dimension=32:
    // Page 1 yields 4 images; Page 2 has 1 MD5-duplicate JPEG (skipped!) and 1 8x8 icon (filtered!) => total saved = 4
    let export_dir = tmp_dir.join("exported");
    let saved_count = handle
        .save_all_images(&export_dir, OutputImageFormat::Png, 32, &cancel, |_, _| {})
        .expect("save_all_images");
    assert_eq!(saved_count, 4, "MD5 duplicate and tiny icon must be excluded");

    let _ = std::fs::remove_dir_all(&tmp_dir);
}


#[test]
fn test_printable_token_sheet_and_paper_standees_pdf() {
    use image::{Rgba, RgbaImage};
    use tokentool_pdf::{
        compute_print_layout, export_printable_pdf, PaperSize, PrintLayoutMode, PrintSheetConfig,
        PrintSheetItem,
    };

    let tmp_dir = std::env::temp_dir().join("tokentool_rs_print_sheet_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Synthetic circular hero token
    let mut token = RgbaImage::from_pixel(128, 128, Rgba([0, 0, 0, 0]));
    for y in 0..128 {
        for x in 0..128 {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 64.0;
            if dx * dx + dy * dy <= 58.0 * 58.0 {
                token.put_pixel(x, y, Rgba([40, 120, 210, 255]));
            }
        }
    }

    // 1. Multi-page Flat Tokens sheet (A4, 1" Medium x 60 copies -> overflows onto page 2!)
    let items_tokens = vec![
        PrintSheetItem {
            name: "Goblin".to_string(),
            image: token.clone(),
            copies: 60,
            size_mm: None,
        },
        PrintSheetItem {
            name: "Boss".to_string(),
            image: token.clone(),
            copies: 1,
            size_mm: Some(50.8),
        },
    ];
    let cfg_tokens = PrintSheetConfig {
        mode: PrintLayoutMode::FlatTokens,
        paper: PaperSize::A4,
        ..PrintSheetConfig::default()
    };
    let plan = compute_print_layout(&items_tokens, &cfg_tokens);
    assert!(plan.page_count >= 2, "61 tokens should span at least 2 A4 pages");
    assert_eq!(plan.slots.len(), 61);

    let tokens_pdf = tmp_dir.join("flat_tokens.pdf");
    let (pages, slots) =
        export_printable_pdf(&items_tokens, &cfg_tokens, &tokens_pdf).expect("export flat tokens pdf");
    assert_eq!(pages, plan.page_count);
    assert_eq!(slots, 61);

    let reloaded = PdfDocumentHandle::open(&tokens_pdf).expect("reopen exported token sheet pdf");
    assert_eq!(reloaded.page_count(), pages);
    let cancel = AtomicBool::new(false);
    let p1_imgs = reloaded.extract_page_images(0, &cancel).expect("extract embedded jpeg");
    assert!(!p1_imgs.is_empty(), "exported PDF page 1 must contain 300 DPI token XObject");

    // 2. Folded Paper Standees (US Letter, silhouette back)
    let items_standees = vec![PrintSheetItem {
        name: "Paladin".to_string(),
        image: token,
        copies: 4,
        size_mm: Some(25.4),
    }];
    let cfg_standees = PrintSheetConfig {
        mode: PrintLayoutMode::PaperStandees,
        paper: PaperSize::UsLetter,
        silhouette_back: true,
        ..PrintSheetConfig::default()
    };
    let standees_pdf = tmp_dir.join("paper_standees.pdf");
    let (spages, sslots) = export_printable_pdf(&items_standees, &cfg_standees, &standees_pdf)
        .expect("export standees pdf");
    assert_eq!(spages, 1);
    assert_eq!(sslots, 4);

    let reloaded_s = PdfDocumentHandle::open(&standees_pdf).expect("reopen exported standees pdf");
    assert_eq!(reloaded_s.page_count(), 1);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
