//! Region editor view.
//!
//! The region editor shows the memory map at the top. Below it are the region list and either the
//! open page or the detail of the selected region.

use zgui::prelude::*;

use super::detail::RegionDetailProps;
use super::list::RegionListProps;
use super::map::MemoryMapProps;
use super::model::RegionEditor;
use super::page::RegionPageProps;
use crate::widgets::controls::ErrorLineProps;

/// Shows the region editor. The children are actions at the end of the header of the region list.
#[component]
pub fn RegionEditorView(
    editor: RegionEditor,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    crate::widgets::controls::install();
    install_stylesheet("kirin-region-editor", include_str!("region_editor.css"));
    let content = move || {
        if let Some(page) = editor.form.page.get() {
            return AnyView::new(view! { RegionPage(editor, page) });
        }
        editor.files.track();
        let selected = editor.selected.get();
        let block = editor
            .layout
            .with(|l| selected.and_then(|i| Some((i, l.blocks.get(i)?.clone()))));
        match block {
            Some((index, block)) => AnyView::new(view! { RegionDetail(editor, block, index) }),
            None => {
                AnyView::new(view! { text(class = "kirin-hint") {{tr!("region-select-hint")}} })
            }
        }
    };
    view! {
        column(class = "ki-regions") {
            MemoryMap(editor)
            row(class = "ki-regions__body") {
                RegionList(editor) {
                    {children.map(|children| children.into_view_once())}
                }
                scroll(class = "ki-regions__detail") {
                    column(class = "ki-regions__content") {
                        {content}
                        ErrorLine(error = editor.error)
                    }
                }
            }
        }
    }
}
