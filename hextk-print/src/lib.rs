//! Module: hextk_print
//! Purpose: Optional GTK3-compatible printing subsystem for HexTk.

#![deny(unsafe_code)]

pub mod print_settings;
pub mod printing;

pub use print_settings::{
    CustomPaperFiles, PageSetup, PaperDefaults, PaperSize, PrintDataError, PrintKeyFile,
    PrintPageRange, PrintSettings, PrintUnit, PrintVariantDictionary, PrintVariantValue, keys,
};
pub use printing::{
    PageSetupUnixDialog, PrintAction, PrintBackend, PrintCapabilities, PrintContext,
    PrintCoordinateUnit, PrintError, PrintFuture, PrintOperation, PrintOperationClass,
    PrintOperationPreview, PrintOperationPreviewClass, PrintPreviewPage,
    PrintPreviewPageSizeEvent, PrintPreviewReadyEvent, PrintPreviewRender, PrintProperties,
    PrintResult, PrintStatus, PrintUnixDialog, UnixPrinter, WeakPrintOperationPreview,
};
