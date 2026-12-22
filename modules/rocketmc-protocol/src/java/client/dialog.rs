use rocketmc_util::text::TextComponent;

use crate::ser::NetworkWriteExt;
use rocketmc_util::version::JavaMinecraftVersion;

pub struct DialogNBT<'a>(pub DialogNBTSource<'a>);

impl<'a> DialogNBT<'a> {
    #[must_use]
    pub const fn from_dialog(dialog: &'a Dialog) -> Self {
        Self(DialogNBTSource::Struct(dialog))
    }

    #[must_use]
    pub const fn from_nbt(compound: &'a rocketmc_nbt::compound::NbtCompound) -> Self {
        Self(DialogNBTSource::Nbt(compound))
    }

    pub fn write_packet_data(
        &self,
        mut write: impl std::io::Write,
        version: &JavaMinecraftVersion,
    ) -> Result<(), crate::ser::WritingError> {
        match &self.0 {
            DialogNBTSource::Struct(_dialog) => Err(crate::ser::WritingError::Message(
                "Serializing Dialog struct to NBT is not supported".to_string(),
            )),
            DialogNBTSource::Nbt(nbt) => {
                let tag = rocketmc_nbt::tag::NbtTag::Compound((*nbt).clone());
                write.write_nbt_with_version(Some(&tag), version)?;
                Ok(())
            }
        }
    }
}

pub enum DialogNBTSource<'a> {
    Struct(&'a Dialog),
    Nbt(&'a rocketmc_nbt::compound::NbtCompound),
}

#[derive(Clone, Debug)]
pub struct Dialog {
    pub r#type: String,
    pub title: TextComponent,
    pub body: Vec<DialogBody>,
    pub inputs: Vec<DialogInput>,
    pub buttons: Vec<ActionButton>,
    pub links: Vec<DialogLink>,
    pub exit_action: Option<DialogAction>,
    pub after_action: Option<String>,
    pub can_close_with_escape: bool,
    pub external_title: Option<TextComponent>,
}

#[derive(Clone, Debug)]
pub enum DialogBody {
    PlainMessage { contents: TextComponent },
    Item { item: i32 }, // TODO: ItemStack serialization to NBT
}

#[derive(Clone, Debug)]
pub enum DialogInput {
    Boolean {
        label: TextComponent,
        default_value: bool,
    },
    Text {
        label: TextComponent,
        placeholder: TextComponent,
        default_value: String,
    },
    NumberRange {
        label: TextComponent,
        min: f32,
        max: f32,
        initial: f32,
        step: f32,
        label_format: Option<String>,
    },
    SingleOption {
        label: TextComponent,
        options: Vec<TextComponent>,
        initial_index: u32,
    },
}

#[derive(Clone, Debug)]
pub struct ActionButton {
    pub text: TextComponent,
    pub tooltip: Option<TextComponent>,
    pub width: Option<u32>,
    pub action: DialogAction,
}

#[derive(Clone, Debug)]
pub enum DialogAction {
    OpenUrl {
        url: String,
    },
    Custom {
        id: String,
        payload: Option<Vec<u8>>,
    },
}

#[derive(Clone, Debug)]
pub struct DialogLink {
    pub label: crate::Label,
    pub url: String,
}

impl Dialog {
    /// Builds a best-effort typed view of an inline dialog compound, for plugin events.
    ///
    /// The compound stays the source of truth for what is sent to the client; fields this
    /// view does not model (item bodies, inputs it cannot read, registry references) are
    /// skipped rather than rejected.
    #[must_use]
    pub fn from_nbt(compound: &rocketmc_nbt::compound::NbtCompound) -> Self {
        use rocketmc_nbt::tag::NbtTag;

        let text = |tag: &NbtTag| TextComponent::from_nbt(tag);
        let text_field = |name: &str| compound.get(name).map(text);

        let body = match compound.get("body") {
            Some(NbtTag::List(items)) => items.iter().filter_map(parse_body).collect(),
            Some(single @ NbtTag::Compound(_)) => parse_body(single).into_iter().collect(),
            _ => Vec::new(),
        };
        let inputs = compound
            .get_list("inputs")
            .map(|items| items.iter().filter_map(parse_input).collect())
            .unwrap_or_default();
        let mut buttons: Vec<ActionButton> = compound
            .get_list("actions")
            .map(|items| items.iter().filter_map(parse_button).collect())
            .unwrap_or_default();
        if let Some(button) = compound.get("action").and_then(parse_button) {
            buttons.push(button);
        }

        Self {
            r#type: compound
                .get_string("type")
                .unwrap_or("minecraft:notice")
                .to_string(),
            title: text_field("title").unwrap_or_else(|| TextComponent::text("")),
            body,
            inputs,
            buttons,
            links: Vec::new(),
            exit_action: compound
                .get("exit_action")
                .and_then(parse_action_button_action),
            after_action: compound.get_string("after_action").map(str::to_string),
            can_close_with_escape: compound.get_bool("can_close_with_escape").unwrap_or(true),
            external_title: text_field("external_title"),
        }
    }
}

fn parse_body(tag: &rocketmc_nbt::tag::NbtTag) -> Option<DialogBody> {
    let rocketmc_nbt::tag::NbtTag::Compound(c) = tag else {
        return None;
    };
    match c.get_string("type")? {
        "minecraft:plain_message" | "plain_message" => Some(DialogBody::PlainMessage {
            contents: TextComponent::from_nbt(c.get("contents")?),
        }),
        _ => None,
    }
}

fn parse_input(tag: &rocketmc_nbt::tag::NbtTag) -> Option<DialogInput> {
    let rocketmc_nbt::tag::NbtTag::Compound(c) = tag else {
        return None;
    };
    let label = TextComponent::from_nbt(c.get("label")?);
    match c.get_string("type")?.trim_start_matches("minecraft:") {
        "boolean" => Some(DialogInput::Boolean {
            label,
            default_value: c.get_bool("initial").unwrap_or(false),
        }),
        "text" => Some(DialogInput::Text {
            label,
            placeholder: TextComponent::text(""),
            default_value: c.get_string("initial").unwrap_or_default().to_string(),
        }),
        _ => None,
    }
}

fn parse_action_button_action(tag: &rocketmc_nbt::tag::NbtTag) -> Option<DialogAction> {
    let rocketmc_nbt::tag::NbtTag::Compound(c) = tag else {
        return None;
    };
    parse_action(c.get("action").unwrap_or(tag))
}

fn parse_action(tag: &rocketmc_nbt::tag::NbtTag) -> Option<DialogAction> {
    let rocketmc_nbt::tag::NbtTag::Compound(c) = tag else {
        return None;
    };
    match c.get_string("type")?.trim_start_matches("minecraft:") {
        "open_url" => Some(DialogAction::OpenUrl {
            url: c.get_string("url")?.to_string(),
        }),
        "custom" | "dynamic/custom" => Some(DialogAction::Custom {
            id: c.get_string("id")?.to_string(),
            payload: None,
        }),
        _ => None,
    }
}

fn parse_button(tag: &rocketmc_nbt::tag::NbtTag) -> Option<ActionButton> {
    let rocketmc_nbt::tag::NbtTag::Compound(c) = tag else {
        return None;
    };
    Some(ActionButton {
        text: TextComponent::from_nbt(c.get("label")?),
        tooltip: c.get("tooltip").map(TextComponent::from_nbt),
        width: c.get_int("width").and_then(|w| u32::try_from(w).ok()),
        action: c
            .get("action")
            .and_then(parse_action)
            .unwrap_or(DialogAction::Custom {
                id: String::new(),
                payload: None,
            }),
    })
}
