//! Default toolkit assets plus the icons used by Kirin's toolbars.
use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ToolbarIcons,
    [
        Command,
        Scan,
        Focus,
        ZoomIn,
        ZoomOut,
        Link,
        Unlink,
        Pin,
        MessageSquare,
        Pencil,
        Hash,
        SquareFunction,
        SquareLibrary,
        Database,
        Braces,
        SquareArrowRightEnter,
        SquareArrowRightExit,
        Variable,
        Quote,
        Tag
    ]
);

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
