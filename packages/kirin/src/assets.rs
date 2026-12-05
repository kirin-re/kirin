//! Serves the default GPUI Kit assets plus the extra icons used by Kirin toolbars.

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ToolbarIcons,
    [
        Scan,
        Focus,
        ZoomIn,
        ZoomOut,
        Link,
        Unlink,
        MessageSquare,
        Pencil,
        Hash,
        SquareFunction,
        SquareLibrary,
        Database,
        Braces,
        Variable,
        Quote,
        Tag
    ]
);

/// Asset source that serves Kirin's toolbar icons and the GPUI Kit assets.
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(icon) = ToolbarIcons.load(path)? {
            return Ok(Some(icon));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ToolbarIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
