//! The inline scripts of `Custom_Image_Header` (`wp-admin/includes/class-custom-image-header.php`):
//! `js_1()` (header text color picker, with the `pickColor()` and `toggle_text()` JavaScript
//! functions) and `js_2()` (the crop step, with the `onEndCrop()` JavaScript function).

#![allow(non_snake_case)]

use oxipress_formatting::escaping::{EscapeContext, esc_js};
use oxipress_php::Value;

/// `Custom_Image_Header::js_1()`'s `pickColor( color )`: shows the chosen header text color
/// on the preview and stores it in `#text-color`.
pub fn pickColor() -> &'static str {
    "\tfunction pickColor(color) {\n\t\t$('#name').css('color', color);\n\t\t$('#desc').css('color', color);\n\t\t$('#text-color').val(color);\n\t}\n"
}

/// `Custom_Image_Header::js_1()`'s `toggle_text()`: shows or hides the header text fields,
/// falling back to the default color when none is set.
pub fn toggle_text() -> &'static str {
    "\tfunction toggle_text() {\n\t\tvar checked = $('#display-header-text').prop('checked'),\n\t\t\ttext_color;\n\t\theader_text_fields.toggle( checked );\n\t\tif ( ! checked )\n\t\t\treturn;\n\t\ttext_color = $('#text-color');\n\t\tif ( '' === text_color.val().replace('#', '') ) {\n\t\t\ttext_color.val( default_color );\n\t\t\tpickColor( default_color );\n\t\t} else {\n\t\t\tpickColor( text_color.val() );\n\t\t}\n\t}\n"
}

/// `Custom_Image_Header::js_2()`'s `onEndCrop( coords )`: copies the crop selection into the
/// hidden form fields.
pub fn onEndCrop() -> &'static str {
    "\tfunction onEndCrop( coords ) {\n\t\tjQuery( '#x1' ).val(coords.x);\n\t\tjQuery( '#y1' ).val(coords.y);\n\t\tjQuery( '#width' ).val(coords.w);\n\t\tjQuery( '#height' ).val(coords.h);\n\t}\n"
}

/// `Custom_Image_Header::js_1()`: the script for steps 1 and 3.
///
/// `default_text_color` is `get_theme_support( 'custom-header', 'default-text-color' )` when the
/// theme supports it; `display_header_text` is `display_header_text()`.
pub fn js_1<C: EscapeContext>(
    ctx: &mut C,
    default_text_color: Option<&str>,
    display_header_text: bool,
) -> String {
    let mut default_color = String::new();
    if let Some(color) = default_text_color {
        default_color = color.to_owned();
        if !default_color.is_empty() && default_color != "0" && !default_color.contains('#') {
            default_color = format!("#{default_color}");
        }
    }
    let default_color = esc_js(ctx, default_color.as_bytes())
        .map(|v| String::from_utf8_lossy(&v.to_string_bytes()).into_owned())
        .unwrap_or_default();
    let mut out = format!(
        "<script>\n(function($){{\n\tvar default_color = '{default_color}',\n\t\theader_text_fields;\n\n"
    );
    out.push_str(pickColor());
    out.push('\n');
    out.push_str(toggle_text());
    out.push_str("\n\t$( function() {\n\t\tvar text_color = $('#text-color');\n\t\theader_text_fields = $('.displaying-header-text');\n\t\ttext_color.wpColorPicker({\n\t\t\tchange: function( event, ui ) {\n\t\t\t\tpickColor( text_color.wpColorPicker('color') );\n\t\t\t},\n\t\t\tclear: function() {\n\t\t\t\tpickColor( '' );\n\t\t\t}\n\t\t});\n\t\t$('#display-header-text').click( toggle_text );\n\t\t");
    if !display_header_text {
        out.push_str("\t\ttoggle_text();\n\t\t");
    }
    out.push_str("\t} );\n})(jQuery);\n</script>\n\t\t");
    out
}

/// `Custom_Image_Header::js_2()`: the crop script for step 2.
///
/// `width`/`height` are `get_theme_support( 'custom-header', 'width' | 'height' )`;
/// `flex_width`/`flex_height` are the matching `current_theme_supports()` checks.
pub fn js_2(width: &Value, height: &Value, flex_width: bool, flex_height: bool) -> String {
    let xinit = width.to_int().unsigned_abs();
    let yinit = height.to_int().unsigned_abs();
    let mut out = String::from("<script>\n");
    out.push_str(onEndCrop());
    out.push_str(&format!(
        "\n\tjQuery( function() {{\n\t\tvar xinit = {xinit};\n\t\tvar yinit = {yinit};\n\t\tvar ratio = xinit / yinit;\n\t\tvar ximg = jQuery('img#upload').width();\n\t\tvar yimg = jQuery('img#upload').height();\n\n\t\tif ( yimg < yinit || ximg < xinit ) {{\n\t\t\tif ( ximg / yimg > ratio ) {{\n\t\t\t\tyinit = yimg;\n\t\t\t\txinit = yinit * ratio;\n\t\t\t}} else {{\n\t\t\t\txinit = ximg;\n\t\t\t\tyinit = xinit / ratio;\n\t\t\t}}\n\t\t}}\n\n\t\tjQuery('img#upload').imgAreaSelect({{\n\t\t\thandles: true,\n\t\t\tkeys: true,\n\t\t\tshow: true,\n\t\t\tx1: 0,\n\t\t\ty1: 0,\n\t\t\tx2: xinit,\n\t\t\ty2: yinit,\n\t\t\t"
    ));
    if !flex_height && !flex_width {
        out.push_str("\t\t\taspectRatio: xinit + ':' + yinit,\n\t\t\t\t");
    }
    if !flex_height {
        out.push_str(&format!(
            "\t\t\tmaxHeight: {},\n\t\t\t\t",
            String::from_utf8_lossy(&height.to_string_bytes())
        ));
    }
    if !flex_width {
        out.push_str(&format!(
            "\t\t\tmaxWidth: {},\n\t\t\t\t",
            String::from_utf8_lossy(&width.to_string_bytes())
        ));
    }
    out.push_str("\t\t\tonInit: function () {\n\t\t\t\tjQuery('#width').val(xinit);\n\t\t\t\tjQuery('#height').val(yinit);\n\t\t\t},\n\t\t\tonSelectChange: function(img, c) {\n\t\t\t\tjQuery('#x1').val(c.x1);\n\t\t\t\tjQuery('#y1').val(c.y1);\n\t\t\t\tjQuery('#width').val(c.width);\n\t\t\t\tjQuery('#height').val(c.height);\n\t\t\t}\n\t\t});\n\t} );\n</script>\n\t\t");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected output from WordPress 7.1.5 run with `php -n` (theme support stubbed).
    const JS2_FIXED: &str = "<script>\n\tfunction onEndCrop( coords ) {\n\t\tjQuery( '#x1' ).val(coords.x);\n\t\tjQuery( '#y1' ).val(coords.y);\n\t\tjQuery( '#width' ).val(coords.w);\n\t\tjQuery( '#height' ).val(coords.h);\n\t}\n\n\tjQuery( function() {\n\t\tvar xinit = 1000;\n\t\tvar yinit = 250;\n\t\tvar ratio = xinit / yinit;\n\t\tvar ximg = jQuery('img#upload').width();\n\t\tvar yimg = jQuery('img#upload').height();\n\n\t\tif ( yimg < yinit || ximg < xinit ) {\n\t\t\tif ( ximg / yimg > ratio ) {\n\t\t\t\tyinit = yimg;\n\t\t\t\txinit = yinit * ratio;\n\t\t\t} else {\n\t\t\t\txinit = ximg;\n\t\t\t\tyinit = xinit / ratio;\n\t\t\t}\n\t\t}\n\n\t\tjQuery('img#upload').imgAreaSelect({\n\t\t\thandles: true,\n\t\t\tkeys: true,\n\t\t\tshow: true,\n\t\t\tx1: 0,\n\t\t\ty1: 0,\n\t\t\tx2: xinit,\n\t\t\ty2: yinit,\n\t\t\t\t\t\taspectRatio: xinit + ':' + yinit,\n\t\t\t\t\t\t\tmaxHeight: 250,\n\t\t\t\t\t\t\tmaxWidth: 1000,\n\t\t\t\t\t\t\tonInit: function () {\n\t\t\t\tjQuery('#width').val(xinit);\n\t\t\t\tjQuery('#height').val(yinit);\n\t\t\t},\n\t\t\tonSelectChange: function(img, c) {\n\t\t\t\tjQuery('#x1').val(c.x1);\n\t\t\t\tjQuery('#y1').val(c.y1);\n\t\t\t\tjQuery('#width').val(c.width);\n\t\t\t\tjQuery('#height').val(c.height);\n\t\t\t}\n\t\t});\n\t} );\n</script>\n\t\t";

    #[test]
    fn js_2_matches_wordpress_for_fixed_and_flexible_headers() {
        let (w, h) = (Value::Int(1000), Value::Int(250));
        assert_eq!(js_2(&w, &h, false, false), JS2_FIXED);
        assert_eq!(
            js_2(&w, &h, false, true),
            JS2_FIXED.replace(
                "\t\t\taspectRatio: xinit + ':' + yinit,\n\t\t\t\t\t\t\tmaxHeight: 250,\n\t\t\t\t",
                ""
            )
        );
        assert_eq!(
            js_2(&w, &h, true, true),
            JS2_FIXED.replace(
                "\t\t\taspectRatio: xinit + ':' + yinit,\n\t\t\t\t\t\t\tmaxHeight: 250,\n\t\t\t\t\t\t\tmaxWidth: 1000,\n\t\t\t\t",
                ""
            )
        );
    }

    struct Ctx {
        hooks: oxipress_hooks::Hooks<Self>,
        tables: oxipress_formatting::entities::EntityTables,
        utf8: Option<bool>,
    }
    impl oxipress_hooks::HookContext for Ctx {
        fn hooks(&mut self) -> &mut oxipress_hooks::Hooks<Self> {
            &mut self.hooks
        }
    }
    impl oxipress_formatting::utf8::Utf8Context for Ctx {
        type Error = std::io::Error;
        fn cached_utf8_charset(&mut self) -> &mut Option<bool> {
            &mut self.utf8
        }
        fn blog_charset(&mut self) -> Result<Value, Self::Error> {
            Ok(Value::String(b"UTF-8".to_vec()))
        }
    }
    impl EscapeContext for Ctx {
        fn entity_tables(&self) -> &oxipress_formatting::entities::EntityTables {
            &self.tables
        }
    }

    #[test]
    fn js_1_matches_wordpress() {
        let mut ctx = Ctx {
            hooks: oxipress_hooks::Hooks::default(),
            tables: Default::default(),
            utf8: None,
        };
        // php -n: js_1() with default-text-color 'fff' and display_header_text() false.
        let expected = "<script>\n(function($){\n\tvar default_color = '#fff',\n\t\theader_text_fields;\n\n\tfunction pickColor(color) {\n\t\t$('#name').css('color', color);\n\t\t$('#desc').css('color', color);\n\t\t$('#text-color').val(color);\n\t}\n\n\tfunction toggle_text() {\n\t\tvar checked = $('#display-header-text').prop('checked'),\n\t\t\ttext_color;\n\t\theader_text_fields.toggle( checked );\n\t\tif ( ! checked )\n\t\t\treturn;\n\t\ttext_color = $('#text-color');\n\t\tif ( '' === text_color.val().replace('#', '') ) {\n\t\t\ttext_color.val( default_color );\n\t\t\tpickColor( default_color );\n\t\t} else {\n\t\t\tpickColor( text_color.val() );\n\t\t}\n\t}\n\n\t$( function() {\n\t\tvar text_color = $('#text-color');\n\t\theader_text_fields = $('.displaying-header-text');\n\t\ttext_color.wpColorPicker({\n\t\t\tchange: function( event, ui ) {\n\t\t\t\tpickColor( text_color.wpColorPicker('color') );\n\t\t\t},\n\t\t\tclear: function() {\n\t\t\t\tpickColor( '' );\n\t\t\t}\n\t\t});\n\t\t$('#display-header-text').click( toggle_text );\n\t\t\t\ttoggle_text();\n\t\t\t} );\n})(jQuery);\n</script>\n\t\t";
        assert_eq!(js_1(&mut ctx, Some("fff"), false), expected);
        // Without default-text-color support and with the header text shown.
        let plain = expected
            .replace("'#fff'", "''")
            .replace("\t\ttoggle_text();\n\t\t", "");
        assert_eq!(js_1(&mut ctx, None, true), plain);
    }
}
