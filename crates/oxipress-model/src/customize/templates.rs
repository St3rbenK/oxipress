//! Underscore (JS) templates printed by the Customizer controls page:
//! - `WP_Customize_Panel::print_template()` (`wp-includes/class-wp-customize-panel.php`)
//! - `WP_Customize_Section::print_template()` (`wp-includes/class-wp-customize-section.php`)
//! - `WP_Customize_Control::print_template()` and `input_attrs()` (`wp-includes/class-wp-customize-control.php`)
//! - `WP_Customize_Themes_Panel` render/content templates (`wp-includes/customize/class-wp-customize-themes-panel.php`)
//! - `WP_Customize_Themes_Section::render_template()`, `filter_bar_content_template()` and
//!   `filter_drawer_content_template()` (`wp-includes/customize/class-wp-customize-themes-section.php`)
//! - `WP_Customize_Nav_Menu_Locations_Control::content_template()`
//!   (`wp-includes/customize/class-wp-customize-nav-menu-locations-control.php`)
//!
//! The static template bodies of the core panel/section/control classes are kept verbatim in
//! `templates/customize_templates.html` (the markup WordPress 7.1.5 prints on `customize.php`,
//! with the WordPress.org links rebranded); the parts that depend on capabilities, theme
//! support or settings are rendered here.

use oxipress_formatting::escaping::{EscapeContext, esc_attr, esc_html};
use oxipress_php::PhpArray;

/// The markup printed on `customize_controls_print_footer_scripts` by
/// `WP_Customize_Manager::render_panel_templates()`, `render_section_templates()`,
/// `render_control_templates()` and `WP_Customize_Nav_Menus::print_templates()`, with
/// `{PLACEHOLDER}` markers for the request-dependent values (see [`TemplateVars`]).
pub const CUSTOMIZE_TEMPLATES: &str = include_str!("templates/customize_templates.html");

/// Request-dependent values used while printing the Customizer templates.
#[derive(Debug, Clone, Default)]
pub struct TemplateVars {
    /// `esc_url( admin_url( 'update-core.php' ) )`.
    pub update_core_url: String,
    /// `wp_create_nonce( 'screen-options-nonce' )`.
    pub screen_option_nonce: String,
    /// The date fields printed by `WP_Customize_Date_Time_Control::content_template()`.
    pub date_time_fields: String,
    /// `WP_Customize_Date_Time_Control::get_timezone_info()['description']`.
    pub date_time_timezone: String,
    /// `esc_js( get_bloginfo( 'name' ) )` for the site icon preview.
    pub site_title_js: String,
    /// `WP_Customize_Manager::is_theme_active()`.
    pub is_theme_active: bool,
    /// `WP_Customize_Manager::branching()`.
    pub branching: bool,
    /// `current_user_can( 'switch_themes' )`.
    pub can_switch_themes: bool,
    /// `current_user_can( 'install_themes' )`.
    pub can_install_themes: bool,
    /// `is_multisite()`.
    pub is_multisite: bool,
    /// `current_theme_supports( 'menus' )`.
    pub supports_menus: bool,
    /// `get_registered_nav_menus()`: location => description (printed unescaped, as core does).
    pub registered_nav_menus: Vec<(String, String)>,
    /// `get_theme_feature_list( false )`: group name => (feature => label).
    pub theme_feature_list: Vec<(String, Vec<(String, String)>)>,
}

fn esc_html_str<C: EscapeContext>(ctx: &mut C, s: &str) -> String {
    esc_html(ctx, s.as_bytes())
        .map(|v| String::from_utf8_lossy(&v.to_string_bytes()).into_owned())
        .unwrap_or_else(|_| s.to_owned())
}

fn esc_attr_str<C: EscapeContext>(ctx: &mut C, s: &str) -> String {
    esc_attr(ctx, s.as_bytes())
        .map(|v| String::from_utf8_lossy(&v.to_string_bytes()).into_owned())
        .unwrap_or_else(|_| s.to_owned())
}

/// Body of the `<script type="text/html" id="{id}">` block in [`CUSTOMIZE_TEMPLATES`]: what the
/// class's `content_template()` / `render_template()` printed between the wrapper's
/// `\n\t\t\t` and `\t\t</script>`.
fn captured_body(id: &str) -> Option<&'static str> {
    let open = format!("<script type=\"text/html\" id=\"{id}\">\n\t\t\t");
    let start = CUSTOMIZE_TEMPLATES.find(&open)? + open.len();
    let rest = &CUSTOMIZE_TEMPLATES[start..];
    let end = rest.find("</script>")?;
    rest.get(..end.checked_sub(2)?)
}

fn fill(body: &str, vars: &TemplateVars) -> String {
    let (locked, locked_allow_override) = if vars.branching {
        (
            "{{ data.lockUser.name }} is already customizing this changeset. Please wait until they are done to try customizing. Your latest changes have been autosaved.",
            "{{ data.lockUser.name }} is already customizing this changeset. Do you want to take over?",
        )
    } else {
        (
            "{{ data.lockUser.name }} is already customizing this site. Please wait until they are done to try customizing. Your latest changes have been autosaved.",
            "{{ data.lockUser.name }} is already customizing this site. Do you want to take over?",
        )
    };
    body.replace("{UPDATE_CORE_URL}", &vars.update_core_url)
        .replace("{SCREEN_OPTION_NONCE}", &vars.screen_option_nonce)
        .replace("{DATE_TIME_FIELDS}", &vars.date_time_fields)
        .replace("{DATE_TIME_TIMEZONE}", &vars.date_time_timezone)
        .replace("{SITE_TITLE_JS}", &vars.site_title_js)
        .replace("{LOCKED_ALLOW_OVERRIDE}", locked_allow_override)
        .replace("{LOCKED}", locked)
}

/// A `WP_Customize_Panel` (or core subclass) instance, as created by
/// `WP_Customize_Manager::render_panel_templates()`.
#[derive(Debug, Clone)]
pub struct CustomizePanel {
    /// `$type`.
    pub kind: String,
}

impl CustomizePanel {
    /// The panel instance for a registered panel class, or `None` for a class with no Rust port.
    pub fn for_class(class: &str) -> Option<Self> {
        let kind = match class {
            "WP_Customize_Panel" => "default",
            "WP_Customize_Themes_Panel" => "themes",
            "WP_Customize_Nav_Menus_Panel" => "nav_menus",
            _ => return None,
        };
        Some(Self {
            kind: kind.to_owned(),
        })
    }

    /// `WP_Customize_Panel::render_template()` (and the `themes` override).
    pub fn render_template(&self, vars: &TemplateVars) -> String {
        if self.kind == "themes" {
            return themes_panel_render_template(vars);
        }
        let id = format!("tmpl-customize-panel-{}", self.kind);
        let body = captured_body(&id).or_else(|| captured_body("tmpl-customize-panel-default"));
        fill(body.unwrap_or_default(), vars)
    }

    /// `WP_Customize_Panel::content_template()` (and the `themes` / `nav_menus` overrides).
    pub fn content_template(&self, vars: &TemplateVars) -> String {
        if self.kind == "themes" {
            return themes_panel_content_template(vars);
        }
        let id = format!("tmpl-customize-panel-{}-content", self.kind);
        let body =
            captured_body(&id).or_else(|| captured_body("tmpl-customize-panel-default-content"));
        fill(body.unwrap_or_default(), vars)
    }

    /// `WP_Customize_Panel::print_template()`.
    pub fn print_template<C: EscapeContext>(&self, ctx: &mut C, vars: &TemplateVars) -> String {
        let kind = esc_attr_str(ctx, &self.kind);
        format!(
            "\t\t<script type=\"text/html\" id=\"tmpl-customize-panel-{kind}-content\">\n\t\t\t{}\t\t</script>\n\t\t<script type=\"text/html\" id=\"tmpl-customize-panel-{kind}\">\n\t\t\t{}\t\t</script>\n\t\t",
            self.content_template(vars),
            self.render_template(vars),
        )
    }
}

/// `WP_Customize_Themes_Panel::render_template()`.
fn themes_panel_render_template(vars: &TemplateVars) -> String {
    let label = if vars.is_theme_active {
        "Active theme"
    } else {
        "Previewing theme"
    };
    let mut out = format!(
        "\t\t<li id=\"accordion-section-{{{{ data.id }}}}\" class=\"accordion-section control-panel-themes\">\n\t\t\t<h3 class=\"accordion-section-title\">\n\t\t\t\t<span class=\"customize-action\">{label}</span> {{{{ data.title }}}}\t\t\t\t"
    );
    if vars.can_switch_themes {
        out.push_str("\t\t\t\t\t<button type=\"button\" class=\"button change-theme\" aria-label=\"Change theme\">Change</button>\n\t\t\t\t");
    }
    out.push_str("\t\t\t</h3>\n\t\t\t<ul class=\"accordion-sub-container control-panel-content\"></ul>\n\t\t</li>\n\t\t");
    out
}

/// `WP_Customize_Themes_Panel::content_template()`.
fn themes_panel_content_template(vars: &TemplateVars) -> String {
    let can_install = vars.can_install_themes && !vars.is_multisite;
    let mut out = String::from(
        "\t\t<li class=\"panel-meta customize-info accordion-section <# if ( ! data.description ) { #> cannot-expand<# } #>\">\n\t\t\t<button class=\"customize-panel-back\" tabindex=\"-1\" type=\"button\"><span class=\"screen-reader-text\">\n\t\t\t\tBack\t\t\t</span></button>\n\t\t\t<div class=\"accordion-section-title\">\n\t\t\t\t<span class=\"preview-notice\">\n\t\t\t\t\tYou are browsing <strong class=\"panel-title\">Themes</strong>\t\t\t\t</span>\n\t\t\t\t",
    );
    if can_install {
        out.push_str("\t\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t\t<button class=\"customize-help-toggle dashicons dashicons-editor-help\" type=\"button\" aria-expanded=\"false\"><span class=\"screen-reader-text\">\n\t\t\t\t\t\t\tHelp\t\t\t\t\t\t</span></button>\n\t\t\t\t\t<# } #>\n\t\t\t\t");
    }
    out.push_str("\t\t\t</div>\n\t\t\t");
    if can_install {
        out.push_str("\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t<div class=\"description customize-panel-description\">\n\t\t\t\t\t\t{{{ data.description }}}\n\t\t\t\t\t</div>\n\t\t\t\t<# } #>\n\t\t\t");
    }
    out.push_str("\n\t\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t</li>\n\t\t<li class=\"customize-themes-full-container-container\">\n\t\t\t<div class=\"customize-themes-full-container\">\n\t\t\t\t<div class=\"customize-themes-notifications\"></div>\n\t\t\t</div>\n\t\t</li>\n\t\t");
    out
}

/// A `WP_Customize_Section` (or core subclass) instance, as created by
/// `WP_Customize_Manager::render_section_templates()`.
#[derive(Debug, Clone)]
pub struct CustomizeSection {
    /// `$type`.
    pub kind: String,
}

impl CustomizeSection {
    /// The section instance for a registered section class, or `None` for a class with no Rust port.
    pub fn for_class(class: &str) -> Option<Self> {
        let kind = match class {
            "WP_Customize_Section" => "default",
            "WP_Customize_Sidebar_Section" => "sidebar",
            "WP_Customize_Themes_Section" => "themes",
            "WP_Customize_Nav_Menu_Section" => "nav_menu",
            _ => return None,
        };
        Some(Self {
            kind: kind.to_owned(),
        })
    }

    /// `WP_Customize_Section::render_template()` (and the `themes` override).
    pub fn render_template<C: EscapeContext>(&self, ctx: &mut C, vars: &TemplateVars) -> String {
        if self.kind == "themes" {
            return ThemesSection.render_template(ctx, vars);
        }
        let id = format!("tmpl-customize-section-{}", self.kind);
        let body = captured_body(&id).or_else(|| captured_body("tmpl-customize-section-default"));
        fill(body.unwrap_or_default(), vars)
    }

    /// `WP_Customize_Section::print_template()`.
    pub fn print_template<C: EscapeContext>(&self, ctx: &mut C, vars: &TemplateVars) -> String {
        format!(
            "\t\t<script type=\"text/html\" id=\"tmpl-customize-section-{}\">\n\t\t\t{}\t\t</script>\n\t\t",
            self.kind,
            self.render_template(ctx, vars),
        )
    }
}

/// `WP_Customize_Themes_Section` (`wp-includes/customize/class-wp-customize-themes-section.php`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ThemesSection;

impl ThemesSection {
    /// `WP_Customize_Themes_Section::render_template()`.
    pub fn render_template<C: EscapeContext>(&self, ctx: &mut C, vars: &TemplateVars) -> String {
        let mut out = String::from(
            "\t\t<li id=\"accordion-section-{{ data.id }}\" class=\"theme-section\">\n\t\t\t<button type=\"button\" class=\"customize-themes-section-title themes-section-{{ data.id }}\">{{ data.title }}</button>\n\t\t\t",
        );
        // `if ( current_user_can( 'install_themes' ) || is_multisite() ) : // @todo Upload support.`
        if vars.can_install_themes || vars.is_multisite {
            out.push_str("\t\t\t");
        }
        out.push_str("\t\t\t<div class=\"customize-themes-section themes-section-{{ data.id }} control-section-content themes-php\">\n\t\t\t\t<div class=\"theme-overlay\" tabindex=\"0\" role=\"dialog\" aria-label=\"Theme Details\"></div>\n\t\t\t\t<div class=\"theme-browser rendered\">\n\t\t\t\t\t<div class=\"customize-preview-header themes-filter-bar\">\n\t\t\t\t\t\t");
        out.push_str(&self.filter_bar_content_template());
        out.push_str("\t\t\t\t\t</div>\n\t\t\t\t\t");
        out.push_str(&self.filter_drawer_content_template(ctx, &vars.theme_feature_list));
        out.push_str("\t\t\t\t\t<div class=\"error unexpected-error\" style=\"display: none; \">\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\tAn unexpected error occurred. Something may be wrong with Oxipress or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"https://github.com/St3rbenK/oxipress/issues\">support forums</a>.\t\t\t\t\t\t</p>\n\t\t\t\t\t</div>\n\t\t\t\t\t<ul class=\"themes\">\n\t\t\t\t\t</ul>\n\t\t\t\t\t<p class=\"no-themes\">No themes found. Try a different search.</p>\n\t\t\t\t\t<p class=\"no-themes-local\">\n\t\t\t\t\t\tNo themes found. Try a different search, or <button type=\"button\" class=\"button-link search-dotorg-themes\">Search Oxipress themes</button>.\t\t\t\t\t</p>\n\t\t\t\t\t<p class=\"spinner\"></p>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t</li>\n\t\t");
        out
    }

    /// `WP_Customize_Themes_Section::filter_bar_content_template()`.
    pub fn filter_bar_content_template(&self) -> String {
        String::from("\t\t<button type=\"button\" class=\"button button-primary customize-section-back customize-themes-mobile-back\">Go to theme sources</button>\n\t\t<# if ( 'wporg' === data.action ) { #>\n\t\t\t<div class=\"themes-filter-container\">\n\t\t\t\t<label for=\"wp-filter-search-input-{{ data.id }}\">Search themes</label>\n\t\t\t\t<div class=\"search-form-input\">\n\t\t\t\t\t<input type=\"search\" id=\"wp-filter-search-input-{{ data.id }}\" aria-describedby=\"{{ data.id }}-live-search-desc\" class=\"wp-filter-search\">\n\t\t\t\t\t<div class=\"search-icon\" aria-hidden=\"true\"></div>\n\t\t\t\t\t<span id=\"{{ data.id }}-live-search-desc\" class=\"screen-reader-text\">\n\t\t\t\t\t\tThe search results will be updated as you type.\t\t\t\t\t</span>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } else { #>\n\t\t\t<div class=\"themes-filter-container\">\n\t\t\t\t<label for=\"{{ data.id }}-themes-filter\">Search themes</label>\n\t\t\t\t<div class=\"search-form-input\">\n\t\t\t\t\t<input type=\"search\" id=\"{{ data.id }}-themes-filter\" aria-describedby=\"{{ data.id }}-live-search-desc\" class=\"wp-filter-search wp-filter-search-themes\" />\n\t\t\t\t\t<div class=\"search-icon\" aria-hidden=\"true\"></div>\n\t\t\t\t\t<span id=\"{{ data.id }}-live-search-desc\" class=\"screen-reader-text\">\n\t\t\t\t\t\tThe search results will be updated as you type.\t\t\t\t\t</span>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } #>\n\t\t<div class=\"filter-themes-wrapper\">\n\t\t\t<# if ( 'wporg' === data.action ) { #>\n\t\t\t<button type=\"button\" class=\"button feature-filter-toggle\">\n\t\t\t\t<span class=\"filter-count-0\">Filter themes</span><span class=\"filter-count-filters\">\n\t\t\t\t\tFilter themes (<span class=\"theme-filter-count\">0</span>)\t\t\t\t</span>\n\t\t\t</button>\n\t\t\t<# } #>\n\t\t\t<div class=\"filter-themes-count\">\n\t\t\t\t<span class=\"themes-displayed\">\n\t\t\t\t\t<span class=\"theme-count\">0</span> themes\t\t\t\t</span>\n\t\t\t</div>\n\t\t</div>\n\t\t")
    }

    /// `WP_Customize_Themes_Section::filter_drawer_content_template()` for
    /// `get_theme_feature_list( false )`.
    pub fn filter_drawer_content_template<C: EscapeContext>(
        &self,
        ctx: &mut C,
        feature_list: &[(String, Vec<(String, String)>)],
    ) -> String {
        let mut out = String::from(
            "\t\t<# if ( 'wporg' === data.action ) { #>\n\t\t\t<div class=\"filter-drawer filter-details\">\n\t\t\t\t",
        );
        for (group_name, features) in feature_list {
            out.push_str(&format!(
                "\t\t\t\t\t<fieldset class=\"filter-group\">\n\t\t\t\t\t\t<legend>{}</legend>\n\t\t\t\t\t\t<div class=\"filter-group-feature\">\n\t\t\t\t\t\t\t",
                esc_html_str(ctx, group_name)
            ));
            for (feature, label) in features {
                let feature = esc_attr_str(ctx, feature);
                out.push_str(&format!(
                    "\t\t\t\t\t\t\t\t<input type=\"checkbox\" id=\"filter-id-{feature}\" value=\"{feature}\" />\n\t\t\t\t\t\t\t\t<label for=\"filter-id-{feature}\">{}</label>\n\t\t\t\t\t\t\t",
                    esc_html_str(ctx, label)
                ));
            }
            out.push_str("\t\t\t\t\t\t</div>\n\t\t\t\t\t</fieldset>\n\t\t\t\t");
        }
        out.push_str("\t\t\t</div>\n\t\t<# } #>\n\t\t");
        out
    }
}

/// A `WP_Customize_Control` (or core subclass) instance, as created by
/// `WP_Customize_Manager::render_control_templates()`.
#[derive(Debug, Clone, Default)]
pub struct CustomizeControl {
    /// `$type`.
    pub kind: String,
    /// `$input_attrs`.
    pub input_attrs: PhpArray,
}

impl CustomizeControl {
    /// The control instance for a registered control class, or `None` for a class with no Rust port.
    pub fn for_class(class: &str) -> Option<Self> {
        let kind = match class {
            "WP_Customize_Control" => "text",
            "WP_Customize_Color_Control" => "color",
            "WP_Customize_Media_Control" => "media",
            "WP_Customize_Upload_Control" => "upload",
            "WP_Customize_Image_Control" => "image",
            "WP_Customize_Background_Image_Control" => "background",
            "WP_Customize_Background_Position_Control" => "background_position",
            "WP_Customize_Cropped_Image_Control" => "cropped_image",
            "WP_Customize_Site_Icon_Control" => "site_icon",
            "WP_Customize_Theme_Control" => "theme",
            "WP_Customize_Code_Editor_Control" => "code_editor",
            "WP_Customize_Date_Time_Control" => "date_time",
            "WP_Customize_Nav_Menu_Control" => "nav_menu",
            "WP_Customize_Nav_Menu_Name_Control" => "nav_menu_name",
            "WP_Customize_Nav_Menu_Locations_Control" => "nav_menu_locations",
            "WP_Customize_Nav_Menu_Auto_Add_Control" => "nav_menu_auto_add",
            "WP_Customize_Nav_Menu_Item_Control" => "nav_menu_item",
            _ => return None,
        };
        Some(Self {
            kind: kind.to_owned(),
            input_attrs: PhpArray::new(),
        })
    }

    /// `WP_Customize_Control::content_template()` (empty in the base class) and the core
    /// subclass overrides.
    pub fn content_template<C: EscapeContext>(&self, ctx: &mut C, vars: &TemplateVars) -> String {
        if self.kind == "nav_menu_locations" {
            return nav_menu_locations_content_template(ctx, vars);
        }
        let id = format!("tmpl-customize-control-{}-content", self.kind);
        captured_body(&id)
            .map(|body| fill(body, vars))
            .unwrap_or_default()
    }

    /// `WP_Customize_Control::print_template()`.
    pub fn print_template<C: EscapeContext>(&self, ctx: &mut C, vars: &TemplateVars) -> String {
        format!(
            "\t\t<script type=\"text/html\" id=\"tmpl-customize-control-{}-content\">\n\t\t\t{}\t\t</script>\n\t\t",
            esc_attr_str(ctx, &self.kind),
            self.content_template(ctx, vars),
        )
    }

    /// `WP_Customize_Control::input_attrs()`: `attr="value" ` for each input attribute.
    pub fn input_attrs<C: EscapeContext>(&self, ctx: &mut C) -> String {
        let mut out = String::new();
        for (attr, value) in self.input_attrs.iter() {
            let attr = match attr {
                oxipress_php::Key::Int(i) => i.to_string(),
                oxipress_php::Key::String(s) => String::from_utf8_lossy(s).into_owned(),
            };
            let value = esc_attr(ctx, &value.to_string_bytes())
                .map(|v| String::from_utf8_lossy(&v.to_string_bytes()).into_owned())
                .unwrap_or_default();
            out.push_str(&format!("{attr}=\"{value}\" "));
        }
        out
    }
}

/// `WP_Customize_Nav_Menu_Locations_Control::content_template()`.
fn nav_menu_locations_content_template<C: EscapeContext>(
    ctx: &mut C,
    vars: &TemplateVars,
) -> String {
    if !vars.supports_menus {
        return String::new();
    }
    let mut out = String::from(
        "\t\t\t<# var elementId; #>\n\t\t\t<ul class=\"menu-location-settings\">\n\t\t\t\t<li class=\"customize-control assigned-menu-locations-title\">\n\t\t\t\t\t<span class=\"customize-control-title\">{{ wp.customize.Menus.data.l10n.locationsTitle }}</span>\n\t\t\t\t\t<# if ( data.isCreating ) { #>\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\tWhere do you want this menu to appear?\t\t\t\t\t\t\t(If you plan to use a menu <a href=\"https://oxipress.github.io/\"  class=\"external-link\" target=\"_blank\">widget<span class=\"screen-reader-text\"> (opens in a new tab)</span></a>, skip this step.)\t\t\t\t\t\t</p>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<p>Here&#8217;s where this menu appears. If you would like to change that, pick another location.</p>\n\t\t\t\t\t<# } #>\n\t\t\t\t</li>\n\n\t\t\t\t",
    );
    for (location, description) in &vars.registered_nav_menus {
        let location = esc_attr_str(ctx, location);
        out.push_str(&format!(
            "\t\t\t\t\t<# elementId = _.uniqueId( 'customize-nav-menu-control-location-' ); #>\n\t\t\t\t\t<li class=\"customize-control customize-control-checkbox assigned-menu-location\">\n\t\t\t\t\t\t<span class=\"customize-inside-control-row\">\n\t\t\t\t\t\t\t<input id=\"{{{{ elementId }}}}\" type=\"checkbox\" data-menu-id=\"{{{{ data.menu_id }}}}\" data-location-id=\"{location}\" class=\"menu-location\" />\n\t\t\t\t\t\t\t<label for=\"{{{{ elementId }}}}\">\n\t\t\t\t\t\t\t\t{description}\t\t\t\t\t\t\t\t<span class=\"theme-location-set\">\n\t\t\t\t\t\t\t\t\t(Current: <span class=\"current-menu-location-name-{location}\"></span>)\t\t\t\t\t\t\t\t</span>\n\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t</span>\n\t\t\t\t\t</li>\n\t\t\t\t"
        ));
    }
    out.push_str("\t\t\t</ul>\n\t\t\t");
    out
}

/// The static templates `WP_Customize_Manager::render_control_templates()` prints after the
/// registered control types (`tmpl-customize-control-default-content` through
/// `tmpl-customize-selected-changeset-status-control`).
pub(crate) fn control_templates_footer(vars: &TemplateVars) -> String {
    let start = CUSTOMIZE_TEMPLATES
        .find("\n\t\t<script type=\"text/html\" id=\"tmpl-customize-control-default-content\">")
        .unwrap_or(0);
    let end = CUSTOMIZE_TEMPLATES
        .find("\t\t<script type=\"text/html\" id=\"tmpl-available-menu-item\">")
        .unwrap_or(CUSTOMIZE_TEMPLATES.len());
    fill(&CUSTOMIZE_TEMPLATES[start..end], vars)
}

/// The templates printed by `WP_Customize_Nav_Menus::print_templates()`.
pub(crate) fn nav_menus_templates() -> String {
    let start = CUSTOMIZE_TEMPLATES
        .find("\t\t<script type=\"text/html\" id=\"tmpl-available-menu-item\">")
        .unwrap_or(CUSTOMIZE_TEMPLATES.len());
    format!("{}\t\t", &CUSTOMIZE_TEMPLATES[start..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxipress_php::{Key, Value};
    use crate::customize::manager::CustomizeManager;
    use crate::customize::nav_menus::CustomizeNavMenus;

    pub(crate) struct Ctx {
        hooks: oxipress_hooks::Hooks<Self>,
        tables: oxipress_formatting::entities::EntityTables,
        utf8: Option<bool>,
    }
    impl Ctx {
        pub(crate) fn new() -> Self {
            Self {
                hooks: oxipress_hooks::Hooks::default(),
                tables: Default::default(),
                utf8: None,
            }
        }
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

    /// WordPress 7.1.5 output (captured with `php -n` and stubbed WP functions), with the
    /// project's WordPress.org rebranding applied.
    fn wp(raw: &str) -> String {
        raw.replace(
            "https://wordpress.org/documentation/article/manage-wordpress-widgets/",
            "https://oxipress.github.io/",
        )
        .replace("https://wordpress.org/support/forums/", "https://github.com/St3rbenK/oxipress/issues")
        .replace("WordPress.org", "Oxipress")
    }

    fn features() -> Vec<(String, Vec<(String, String)>)> {
        vec![
            (
                "Subject".into(),
                vec![
                    ("blog".into(), "Blog".into()),
                    ("food-and-drink".into(), "Food & Drink".into()),
                ],
            ),
            ("Layout".into(), vec![("grid-layout".into(), "Grid Layout".into())]),
        ]
    }

    #[test]
    fn themes_panel_templates_match_wordpress() {
        let mut vars = TemplateVars {
            is_theme_active: true,
            can_switch_themes: true,
            ..Default::default()
        };
        let panel = CustomizePanel::for_class("WP_Customize_Themes_Panel").unwrap();
        assert_eq!(
            panel.render_template(&vars),
            wp(include_str!("templates/wp715/tp_render_active_switch.html"))
        );
        vars.is_theme_active = false;
        vars.can_switch_themes = false;
        assert_eq!(
            panel.render_template(&vars),
            wp(include_str!("templates/wp715/tp_render_inactive_nocap.html"))
        );
        vars.can_install_themes = true;
        assert_eq!(
            panel.content_template(&vars),
            wp(include_str!("templates/wp715/tp_content_install.html"))
        );
        vars.can_install_themes = false;
        assert_eq!(
            panel.content_template(&vars),
            wp(include_str!("templates/wp715/tp_content_nocap.html"))
        );
    }

    #[test]
    fn themes_section_templates_match_wordpress() {
        let mut ctx = Ctx::new();
        let section = ThemesSection;
        assert_eq!(
            section.filter_bar_content_template(),
            wp(include_str!("templates/wp715/ts_bar.html"))
        );
        assert_eq!(
            section.filter_drawer_content_template(&mut ctx, &features()),
            wp(include_str!("templates/wp715/ts_drawer.html"))
        );
        assert_eq!(
            section.filter_drawer_content_template(&mut ctx, &[]),
            wp(include_str!("templates/wp715/ts_drawer_empty.html"))
        );
        let vars = TemplateVars {
            theme_feature_list: features(),
            ..Default::default()
        };
        assert_eq!(
            section.render_template(&mut ctx, &vars),
            wp(include_str!("templates/wp715/ts_render.html"))
        );
    }

    #[test]
    fn nav_menu_locations_template_matches_wordpress() {
        let mut ctx = Ctx::new();
        let control = CustomizeControl::for_class("WP_Customize_Nav_Menu_Locations_Control").unwrap();
        let mut vars = TemplateVars::default();
        assert_eq!(control.content_template(&mut ctx, &vars), "");
        vars.supports_menus = true;
        vars.registered_nav_menus = vec![
            ("primary".into(), "Primary <b>Menu</b>".into()),
            ("foot\"er".into(), "Footer".into()),
        ];
        assert_eq!(
            control.content_template(&mut ctx, &vars),
            wp(include_str!("templates/wp715/nl_menus.html"))
        );
    }

    #[test]
    fn nav_menus_available_items_match_wordpress() {
        let mut ctx = Ctx::new();
        let nav = CustomizeNavMenus::default();
        let item = |kind: &str, object: &str, title: &str, label: Option<&str>| {
            let mut a = PhpArray::new();
            a.insert(Key::from_bytes("type".as_bytes().to_vec()), Value::String(kind.as_bytes().to_vec()));
            a.insert(Key::from_bytes("object".as_bytes().to_vec()), Value::String(object.as_bytes().to_vec()));
            a.insert(Key::from_bytes("title".as_bytes().to_vec()), Value::String(title.as_bytes().to_vec()));
            if let Some(label) = label {
                a.insert(Key::from_bytes("type_label".as_bytes().to_vec()), Value::String(label.as_bytes().to_vec()));
            }
            a
        };
        assert_eq!(
            nav.print_post_type_container(
                &mut ctx,
                &item("post_type", "page", "Pages & co", Some("Page")),
                Some("Add <page>")
            ),
            include_str!("templates/wp715/nm_page_cap.html")
        );
        assert_eq!(
            nav.print_post_type_container(&mut ctx, &item("post_type", "page", "Pages", Some("Page")), None),
            include_str!("templates/wp715/nm_page_nocap.html")
        );
        assert_eq!(
            nav.print_post_type_container(&mut ctx, &item("taxonomy", "category", "Categories", None), None),
            include_str!("templates/wp715/nm_tax.html")
        );
        assert_eq!(
            nav.print_custom_links_available_menu_item(),
            include_str!("templates/wp715/nm_custom.html")
        );
    }

    #[test]
    fn available_item_types_lists_post_types_then_taxonomies() {
        let mut ctx = Ctx::new();
        let object = |name: &str, plural: &str, singular: &str| {
            let mut labels = PhpArray::new();
            labels.insert(Key::from_bytes("name".as_bytes().to_vec()), Value::String(plural.as_bytes().to_vec()));
            labels.insert(Key::from_bytes("singular_name".as_bytes().to_vec()), Value::String(singular.as_bytes().to_vec()));
            let mut o = PhpArray::new();
            o.insert(Key::from_bytes("name".as_bytes().to_vec()), Value::String(name.as_bytes().to_vec()));
            o.insert(Key::from_bytes("labels".as_bytes().to_vec()), Value::Array(labels));
            Value::Array(o)
        };
        let types = CustomizeNavMenus::available_item_types(
            &mut ctx,
            &[object("post", "Posts", "Post")],
            &[object("category", "Categories", "Category")],
        );
        let rows: Vec<Vec<String>> = types
            .iter()
            .map(|(_, v)| match v {
                Value::Array(a) => ["title", "type_label", "type", "object"]
                    .iter()
                    .map(|k| String::from_utf8_lossy(&a.get_bytes(k.as_bytes()).unwrap().to_string_bytes()).into_owned())
                    .collect(),
                _ => panic!(),
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                vec!["Posts", "Post", "post_type", "post"],
                vec!["Categories", "Category", "taxonomy", "category"],
            ]
        );
    }

    /// Recovers `get_theme_feature_list( false )` from the captured drawer markup.
    fn captured_feature_list() -> Vec<(String, Vec<(String, String)>)> {
        let mut list = Vec::new();
        let start = CUSTOMIZE_TEMPLATES.find("<div class=\"filter-drawer filter-details\">").unwrap();
        let end = start + CUSTOMIZE_TEMPLATES[start..].find("<# } #>").unwrap();
        let drawer = &CUSTOMIZE_TEMPLATES[start..end];
        for group in drawer.split("<legend>").skip(1) {
            let name = &group[..group.find("</legend>").unwrap()];
            let mut features = Vec::new();
            for feature in group.split("<input type=\"checkbox\" id=\"filter-id-").skip(1) {
                let id = &feature[..feature.find('"').unwrap()];
                let label_start = feature.find("<label").unwrap();
                let label_start = label_start + feature[label_start..].find('>').unwrap() + 1;
                let label = &feature[label_start..label_start + feature[label_start..].find("</label>").unwrap()];
                features.push((id.to_owned(), label.replace("&amp;", "&")));
            }
            list.push((name.replace("&amp;", "&"), features));
        }
        list
    }

    #[test]
    fn rendered_templates_reproduce_captured_wordpress_output() {
        let mut ctx = Ctx::new();
        let mut manager = CustomizeManager::new("twentytwentyfive", "twentytwentyfive", "Twenty Twenty-Five");
        manager.original_stylesheet = "twentytwentyfive".into();
        for panel in ["WP_Customize_Panel", "WP_Customize_Themes_Panel", "WP_Customize_Nav_Menus_Panel"] {
            manager.register_panel_type(panel);
        }
        for section in ["WP_Customize_Section", "WP_Customize_Sidebar_Section", "WP_Customize_Themes_Section"] {
            manager.register_section_type(section);
        }
        for control in [
            "WP_Customize_Color_Control",
            "WP_Customize_Media_Control",
            "WP_Customize_Upload_Control",
            "WP_Customize_Image_Control",
            "WP_Customize_Background_Image_Control",
            "WP_Customize_Background_Position_Control",
            "WP_Customize_Cropped_Image_Control",
            "WP_Customize_Site_Icon_Control",
            "WP_Customize_Theme_Control",
            "WP_Customize_Code_Editor_Control",
            "WP_Customize_Date_Time_Control",
            "WP_Customize_Nav_Menu_Control",
            "WP_Customize_Nav_Menu_Name_Control",
            "WP_Customize_Nav_Menu_Locations_Control",
            "WP_Customize_Nav_Menu_Auto_Add_Control",
            "WP_Customize_Nav_Menu_Item_Control",
        ] {
            manager.register_control_type(control);
        }
        let vars = TemplateVars {
            update_core_url: "{UPDATE_CORE_URL}".into(),
            screen_option_nonce: "{SCREEN_OPTION_NONCE}".into(),
            date_time_fields: "{DATE_TIME_FIELDS}".into(),
            date_time_timezone: "{DATE_TIME_TIMEZONE}".into(),
            site_title_js: "{SITE_TITLE_JS}".into(),
            is_theme_active: true,
            can_switch_themes: true,
            can_install_themes: true,
            theme_feature_list: captured_feature_list(),
            ..Default::default()
        };
        let mut out = String::from("\t");
        out.push_str(&manager.render_panel_templates(&mut ctx, &vars));
        out.push_str(&manager.render_section_templates(&mut ctx, &vars));
        out.push_str(&manager.render_control_templates(&mut ctx, &vars));
        out.push_str(&CustomizeNavMenus::default().print_templates());
        let expected = fill(&format!("{CUSTOMIZE_TEMPLATES}\t\t"), &vars);
        if out != expected {
            let at = out.bytes().zip(expected.bytes()).take_while(|(a, b)| a == b).count();
            panic!(
                "differs at byte {at}: got {:?} expected {:?}",
                &out[at.saturating_sub(80)..(at + 120).min(out.len())],
                &expected[at.saturating_sub(80)..(at + 120).min(expected.len())]
            );
        }
    }

    #[test]
    fn input_attrs_escapes_values() {
        let mut ctx = Ctx::new();
        let mut control = CustomizeControl::for_class("WP_Customize_Control").unwrap_or_default();
        control.input_attrs.insert(Key::from_bytes("placeholder".as_bytes().to_vec()), Value::String(b"a \"b\" & c".to_vec()));
        control.input_attrs.insert(Key::from_bytes("min".as_bytes().to_vec()), Value::Int(3));
        // Core: input_attrs() echoes `$attr="esc_attr( $value )" ` for each attribute.
        assert_eq!(control.input_attrs(&mut ctx), "placeholder=\"a &quot;b&quot; &amp; c\" min=\"3\" ");
    }
}
