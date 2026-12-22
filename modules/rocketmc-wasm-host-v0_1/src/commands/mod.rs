use wasmtime::component::{Access, HasSelf, Resource};

use crate::{
    commands::executor::{WasmCommandExecutor, WasmCommandSuggestionProvider},
    rocketmc::{
        self,
        plugin::{
            command::{
                Arg, ArgumentType, Command, CommandNode, CommandSender, CommandSenderType,
                ConsumedArgs, PermissionLevel, StringType,
            },
            common::{BlockPos as WitBlockPos, Locale, Position},
            player::Player,
            server::Server,
            text::TextComponent,
            world::World,
        },
    },
};
use rocketmc_core::command::{
    argument_builder::{argument, literal},
    argument_types::{
        block::BlockArgumentType,
        block_predicate::BlockPredicateArgumentType,
        component::ComponentArgumentType,
        coordinates::{
            block_pos::BlockPosArgumentType, rotation::RotationArgumentType,
            vec2::Vec2ArgumentType, vec3::Vec3ArgumentType,
        },
        core::{
            bool::BoolArgumentType, double::DoubleArgumentType, float::FloatArgumentType,
            integer::IntegerArgumentType, long::LongArgumentType, string::StringArgumentType,
        },
        entity::EntityArgumentType,
        entity_anchor::EntityAnchorArgumentType,
        game_profile::GameProfileArgumentType,
        gamemode::GameModeArgumentType,
        identifier::IdentifierArgumentType,
        item::ItemStackArgumentType,
        item_predicate::ItemPredicateArgumentType,
        time::TimeArgumentType,
    },
};
use rocketmc_wasm_host_common::state::{PluginHostState, WasmCommand, WasmCommandNode};

pub mod executor;

impl rocketmc::plugin::command::Host for PluginHostState {}

impl rocketmc::plugin::command::HostConsumedArgs for PluginHostState {
    #[expect(clippy::too_many_lines)]
    fn get_value(
        &mut self,
        consumed_args: Resource<ConsumedArgs>,
        key: String,
    ) -> wasmtime::Result<Arg> {
        use rocketmc_wasm_host_common::args::OwnedArg;

        let resource = self.get(&consumed_args)?;

        let Some(owned_arg) = resource.get(&key).cloned() else {
            return Ok(Arg::Simple(String::new()));
        };

        Ok(match owned_arg {
            OwnedArg::Simple(s) => Arg::Simple(s),
            OwnedArg::Msg(s) => Arg::Msg(s),
            OwnedArg::Bool(b) => Arg::Bool(b),
            OwnedArg::Item(s) => Arg::Item(s),
            OwnedArg::ItemPredicate(s) => Arg::ItemPredicate(s),
            OwnedArg::ResourceLocation(s) => Arg::ResourceLocation(s),
            OwnedArg::Block(s) => Arg::Block(s),
            OwnedArg::BlockPredicate(s) => Arg::BlockPredicate(s),
            OwnedArg::Time(t) => Arg::Time(t),
            OwnedArg::Num(n) => {
                use rocketmc_wasm_host_common::args::{NotInBounds, Number};
                let convert_num = |n: Number| match n {
                    Number::F64(v) => rocketmc::plugin::command::Number::Float64(v),
                    Number::F32(v) => rocketmc::plugin::command::Number::Float32(v),
                    Number::I32(v) => rocketmc::plugin::command::Number::Int32(v),
                    Number::I64(v) => rocketmc::plugin::command::Number::Int64(v),
                };
                Arg::Num(n.map(convert_num).map_err(|e| match e {
                    NotInBounds::LowerBound(a, b) => {
                        rocketmc::plugin::command::NotInBounds::LowerBound((
                            convert_num(a),
                            convert_num(b),
                        ))
                    }
                    NotInBounds::UpperBound(a, b) => {
                        rocketmc::plugin::command::NotInBounds::UpperBound((
                            convert_num(a),
                            convert_num(b),
                        ))
                    }
                }))
            }
            OwnedArg::BlockPos(p) => Arg::BlockPos(WitBlockPos {
                x: p.0.x,
                y: p.0.y,
                z: p.0.z,
            }),
            OwnedArg::Pos3D(v) => Arg::Pos3d((v.x, v.y, v.z)),
            OwnedArg::Pos2D(v) => Arg::Pos2d((v.x, v.y)),
            OwnedArg::Rotation(a, b, c, d) => Arg::Rotation((a, b, c, d)),
            OwnedArg::GameMode(g) => Arg::Gamemode(match g {
                rocketmc_util::GameMode::Survival => rocketmc::plugin::common::GameMode::Survival,
                rocketmc_util::GameMode::Creative => rocketmc::plugin::common::GameMode::Creative,
                rocketmc_util::GameMode::Adventure => rocketmc::plugin::common::GameMode::Adventure,
                rocketmc_util::GameMode::Spectator => rocketmc::plugin::common::GameMode::Spectator,
            }),
            OwnedArg::Difficulty(d) => Arg::Difficulty(match d {
                rocketmc_util::Difficulty::Peaceful => {
                    rocketmc::plugin::server::Difficulty::Peaceful
                }
                rocketmc_util::Difficulty::Easy => rocketmc::plugin::server::Difficulty::Easy,
                rocketmc_util::Difficulty::Normal => rocketmc::plugin::server::Difficulty::Normal,
                rocketmc_util::Difficulty::Hard => rocketmc::plugin::server::Difficulty::Hard,
            }),
            OwnedArg::Players(players) => {
                let mut resources = Vec::new();
                for p in players {
                    if let Ok(r) = self.add(p) {
                        resources.push(r);
                    }
                }
                Arg::Players(resources)
            }
            OwnedArg::Particle(p) => Arg::Particle(format!("{p:?}")),
            OwnedArg::TextComponent(t) => Arg::TextComponent(self.add(t)?),
            OwnedArg::BossbarColor(c) => Arg::BossbarColor(match c {
                rocketmc_core::world::bossbar::BossbarColor::Pink => {
                    rocketmc::plugin::command::BossbarColor::Pink
                }
                rocketmc_core::world::bossbar::BossbarColor::Blue => {
                    rocketmc::plugin::command::BossbarColor::Blue
                }
                rocketmc_core::world::bossbar::BossbarColor::Red => {
                    rocketmc::plugin::command::BossbarColor::Red
                }
                rocketmc_core::world::bossbar::BossbarColor::Green => {
                    rocketmc::plugin::command::BossbarColor::Green
                }
                rocketmc_core::world::bossbar::BossbarColor::Yellow => {
                    rocketmc::plugin::command::BossbarColor::Yellow
                }
                rocketmc_core::world::bossbar::BossbarColor::Purple => {
                    rocketmc::plugin::command::BossbarColor::Purple
                }
                rocketmc_core::world::bossbar::BossbarColor::White => {
                    rocketmc::plugin::command::BossbarColor::White
                }
            }),
            OwnedArg::BossbarStyle(s) => Arg::BossbarStyle(match s {
                rocketmc_core::world::bossbar::BossbarDivisions::NoDivision => {
                    rocketmc::plugin::command::BossbarStyle::NoDivision
                }
                rocketmc_core::world::bossbar::BossbarDivisions::Notches6 => {
                    rocketmc::plugin::command::BossbarStyle::Notches6
                }
                rocketmc_core::world::bossbar::BossbarDivisions::Notches10 => {
                    rocketmc::plugin::command::BossbarStyle::Notches10
                }
                rocketmc_core::world::bossbar::BossbarDivisions::Notches12 => {
                    rocketmc::plugin::command::BossbarStyle::Notches12
                }
                rocketmc_core::world::bossbar::BossbarDivisions::Notches20 => {
                    rocketmc::plugin::command::BossbarStyle::Notches20
                }
            }),
            OwnedArg::SoundCategory(s) => Arg::SoundCategory(match s {
                rocketmc_data::sound::SoundCategory::Master
                | rocketmc_data::sound::SoundCategory::Ui => {
                    rocketmc::plugin::command::SoundCategory::Master
                }
                rocketmc_data::sound::SoundCategory::Music => {
                    rocketmc::plugin::command::SoundCategory::Music
                }
                rocketmc_data::sound::SoundCategory::Records => {
                    rocketmc::plugin::command::SoundCategory::Records
                }
                rocketmc_data::sound::SoundCategory::Weather => {
                    rocketmc::plugin::command::SoundCategory::Weather
                }
                rocketmc_data::sound::SoundCategory::Blocks => {
                    rocketmc::plugin::command::SoundCategory::Blocks
                }
                rocketmc_data::sound::SoundCategory::Hostile => {
                    rocketmc::plugin::command::SoundCategory::Hostile
                }
                rocketmc_data::sound::SoundCategory::Neutral => {
                    rocketmc::plugin::command::SoundCategory::Neutral
                }
                rocketmc_data::sound::SoundCategory::Players => {
                    rocketmc::plugin::command::SoundCategory::Players
                }
                rocketmc_data::sound::SoundCategory::Ambient => {
                    rocketmc::plugin::command::SoundCategory::Ambient
                }
                rocketmc_data::sound::SoundCategory::Voice => {
                    rocketmc::plugin::command::SoundCategory::Voice
                }
            }),
            OwnedArg::DamageType(d) => Arg::DamageType(d.message_id.to_string()),
            OwnedArg::Effect(e) => Arg::Effect(e.minecraft_name.to_string()),
            OwnedArg::Enchantment(e) => Arg::Enchantment(e.name.to_string()),
            OwnedArg::Advancement(a) => Arg::Advancement(a.to_string()),
            OwnedArg::EntityAnchor(a) => Arg::EntityAnchor(match a {
                rocketmc_core::command::argument_types::entity_anchor::EntityAnchor::Eyes => {
                    rocketmc::plugin::command::EntityAnchor::Eyes
                }
                rocketmc_core::command::argument_types::entity_anchor::EntityAnchor::Feet => {
                    rocketmc::plugin::command::EntityAnchor::Feet
                }
            }),
            // These types don't have direct WIT resource mappings yet
            OwnedArg::Entities(_) | OwnedArg::Entity(_) | OwnedArg::GameProfiles(_) => {
                Arg::Simple(String::new())
            }
        })
    }

    fn drop(&mut self, rep: Resource<ConsumedArgs>) -> wasmtime::Result<()> {
        self.drop(rep)
    }
}

impl rocketmc::plugin::command::HostCommand for PluginHostState {
    fn new(
        &mut self,
        names: Vec<String>,
        description: String,
    ) -> wasmtime::Result<Resource<Command>> {
        self.add(WasmCommand::new(names, description))
            .map_err(|_| wasmtime::Error::msg("Failed to add command resource"))
    }

    fn then(
        &mut self,
        command: Resource<Command>,
        node: Resource<CommandNode>,
    ) -> wasmtime::Result<()> {
        let node_data = self.take(node)?;
        let command_res = self.get_mut(&command)?;
        let cmd = std::mem::replace(command_res, WasmCommand::new(Vec::new(), String::new()));
        *command_res = cmd.then(node_data);
        Ok(())
    }

    fn execute_with_handler_id(
        &mut self,
        command: Resource<Command>,
        handler_id: u32,
    ) -> wasmtime::Result<()> {
        let plugin = self
            .plugin
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| wasmtime::Error::msg("Plugin dropped"))?;
        let server = self
            .server
            .clone()
            .ok_or_else(|| wasmtime::Error::msg("Server not initialized"))?;

        let executor = WasmCommandExecutor {
            handler_id,
            plugin,
            server,
        };
        let command_res = self.get_mut(&command)?;
        let cmd = std::mem::replace(command_res, WasmCommand::new(Vec::new(), String::new()));
        *command_res = cmd.executes(executor);
        Ok(())
    }

    fn drop(&mut self, rep: Resource<Command>) -> wasmtime::Result<()> {
        self.drop(rep)
    }
}

impl rocketmc::plugin::command::HostCommandSender for PluginHostState {
    fn get_command_sender_type(
        &mut self,
        res: Resource<CommandSender>,
    ) -> wasmtime::Result<CommandSenderType> {
        let sender = self.get(&res)?.clone();
        match sender {
            rocketmc_core::command::CommandSender::Console => Ok(CommandSenderType::Console),
            rocketmc_core::command::CommandSender::Player(player) => {
                Ok(CommandSenderType::Player(self.add(player)?))
            }
            rocketmc_core::command::CommandSender::CommandBlock(block_entity, world) => Ok(
                CommandSenderType::CommandBlock((self.add(block_entity)?, self.add(world)?)),
            ),
            rocketmc_core::command::CommandSender::Dummy => Ok(CommandSenderType::Dummy),
        }
    }

    fn get_name(&mut self, sender: Resource<CommandSender>) -> wasmtime::Result<String> {
        Ok(self.get(&sender)?.to_string())
    }

    fn send_message(
        &mut self,
        sender: Resource<CommandSender>,
        text: Resource<TextComponent>,
    ) -> wasmtime::Result<()> {
        let component = self.take(text)?;
        self.get(&sender)?.send_message(component);
        Ok(())
    }

    fn send_system_message(
        &mut self,
        sender: Resource<CommandSender>,
        text: Resource<TextComponent>,
    ) -> wasmtime::Result<()> {
        let component = self.take(text)?;
        self.get(&sender)?.send_message(component);
        Ok(())
    }

    fn send_error(
        &mut self,
        sender: Resource<CommandSender>,
        text: Resource<TextComponent>,
    ) -> wasmtime::Result<()> {
        let component = self.take(text)?;
        self.get(&sender)?
            .send_message(component.color(rocketmc_util::text::color::Color::Named(
                rocketmc_util::text::color::NamedColor::Red,
            )));
        Ok(())
    }

    fn set_success_count(
        &mut self,
        sender: Resource<CommandSender>,
        count: i32,
    ) -> wasmtime::Result<()> {
        self.get_mut(&sender)?.set_success_count(count as u32);
        Ok(())
    }

    fn is_player(&mut self, sender: Resource<CommandSender>) -> wasmtime::Result<bool> {
        Ok(matches!(
            self.get(&sender)?,
            rocketmc_core::command::CommandSender::Player(_)
        ))
    }

    fn is_console(&mut self, sender: Resource<CommandSender>) -> wasmtime::Result<bool> {
        Ok(matches!(
            self.get(&sender)?,
            rocketmc_core::command::CommandSender::Console
        ))
    }

    fn as_player(
        &mut self,
        sender: Resource<CommandSender>,
    ) -> wasmtime::Result<Option<Resource<Player>>> {
        if let rocketmc_core::command::CommandSender::Player(player) = &self.get(&sender)? {
            Ok(Some(self.add(player.clone()).map_err(|_| {
                wasmtime::Error::msg("Failed to add player resource")
            })?))
        } else {
            Ok(None)
        }
    }

    fn permission_level(
        &mut self,
        sender: Resource<CommandSender>,
    ) -> wasmtime::Result<PermissionLevel> {
        Ok(match self.get(&sender)?.permission_lvl() {
            rocketmc_util::PermissionLvl::Zero => PermissionLevel::Zero,
            rocketmc_util::PermissionLvl::One => PermissionLevel::One,
            rocketmc_util::PermissionLvl::Two => PermissionLevel::Two,
            rocketmc_util::PermissionLvl::Three => PermissionLevel::Three,
            rocketmc_util::PermissionLvl::Four => PermissionLevel::Four,
        })
    }

    fn has_permission_level(
        &mut self,
        sender: Resource<CommandSender>,
        level: PermissionLevel,
    ) -> wasmtime::Result<bool> {
        let required = match level {
            PermissionLevel::Zero => rocketmc_util::PermissionLvl::Zero,
            PermissionLevel::One => rocketmc_util::PermissionLvl::One,
            PermissionLevel::Two => rocketmc_util::PermissionLvl::Two,
            PermissionLevel::Three => rocketmc_util::PermissionLvl::Three,
            PermissionLevel::Four => rocketmc_util::PermissionLvl::Four,
        };
        Ok(self.get(&sender)?.permission_lvl() >= required)
    }

    fn position(&mut self, sender: Resource<CommandSender>) -> wasmtime::Result<Option<Position>> {
        Ok(self.get(&sender)?.position().map(|p| (p.x, p.y, p.z)))
    }

    fn world(
        &mut self,
        sender: Resource<CommandSender>,
    ) -> wasmtime::Result<Option<Resource<World>>> {
        if let Some(world) = self.get(&sender)?.world() {
            Ok(Some(self.add(world).map_err(|_| {
                wasmtime::Error::msg("Failed to add world resource")
            })?))
        } else {
            Ok(None)
        }
    }

    fn get_locale(&mut self, sender: Resource<CommandSender>) -> wasmtime::Result<Locale> {
        Ok(map_util_locale_to_wit(self.get(&sender)?.get_locale()))
    }

    fn should_receive_feedback(
        &mut self,
        sender: Resource<CommandSender>,
    ) -> wasmtime::Result<bool> {
        Ok(self.get(&sender)?.should_receive_feedback())
    }

    fn should_broadcast_console_to_ops(
        &mut self,
        sender: Resource<CommandSender>,
    ) -> wasmtime::Result<bool> {
        Ok(self.get(&sender)?.should_broadcast_console_to_ops())
    }

    fn should_track_output(&mut self, sender: Resource<CommandSender>) -> wasmtime::Result<bool> {
        Ok(self.get(&sender)?.should_track_output())
    }

    fn drop(&mut self, rep: Resource<CommandSender>) -> wasmtime::Result<()> {
        self.drop(rep)
    }
}

impl rocketmc::plugin::command::HostCommandSenderWithStore<PluginHostState>
    for HasSelf<PluginHostState>
{
    async fn has_permission(
        mut host: Access<'_, PluginHostState, Self>,
        sender: Resource<CommandSender>,
        server: /* borrow */ Resource<Server>,
        node: String,
    ) -> wasmtime::Result<bool> {
        let (sender, server, plugin) = {
            let state = host.get();
            let sender = state.get(&sender)?.clone();
            let server = state.get(&server)?.clone();
            let plugin = state
                .plugin
                .as_ref()
                .and_then(std::sync::Weak::upgrade)
                .ok_or_else(|| wasmtime::Error::msg("Plugin instance not available"))?;
            (sender, server, plugin)
        };

        plugin
            .store
            .pump_blocking(&mut host, move || sender.has_permission(&server, &node))
            .await
    }
}

impl rocketmc::plugin::command::HostCommandNode for PluginHostState {
    fn literal(&mut self, name: String) -> wasmtime::Result<Resource<CommandNode>> {
        self.add(WasmCommandNode::Literal(literal(name)))
            .map_err(|_| wasmtime::Error::msg("Failed to add literal node"))
    }

    fn argument(
        &mut self,
        name: String,
        arg_type: ArgumentType,
    ) -> wasmtime::Result<Resource<CommandNode>> {
        let node = match arg_type {
            ArgumentType::Bool => WasmCommandNode::Argument(argument(name, BoolArgumentType)),
            ArgumentType::Float((min, max)) => WasmCommandNode::Argument(argument(
                name,
                FloatArgumentType::new(min.unwrap_or(f32::MIN), max.unwrap_or(f32::MAX)),
            )),
            ArgumentType::Double((min, max)) => WasmCommandNode::Argument(argument(
                name,
                DoubleArgumentType::new(min.unwrap_or(f64::MIN), max.unwrap_or(f64::MAX)),
            )),
            ArgumentType::Integer((min, max)) => WasmCommandNode::Argument(argument(
                name,
                IntegerArgumentType::new(min.unwrap_or(i32::MIN), max.unwrap_or(i32::MAX)),
            )),
            ArgumentType::Long((min, max)) => WasmCommandNode::Argument(argument(
                name,
                LongArgumentType::new(min.unwrap_or(i64::MIN), max.unwrap_or(i64::MAX)),
            )),
            ArgumentType::String(st) => match st {
                StringType::SingleWord => {
                    WasmCommandNode::Argument(argument(name, StringArgumentType::SingleWord))
                }
                StringType::Quotable => {
                    WasmCommandNode::Argument(argument(name, StringArgumentType::QuotablePhrase))
                }
                StringType::Greedy => {
                    WasmCommandNode::Argument(argument(name, StringArgumentType::GreedyPhrase))
                }
            },
            ArgumentType::Entities => {
                WasmCommandNode::Argument(argument(name, EntityArgumentType::Entities))
            }
            ArgumentType::Entity => {
                WasmCommandNode::Argument(argument(name, EntityArgumentType::Entity))
            }
            ArgumentType::Players => {
                WasmCommandNode::Argument(argument(name, EntityArgumentType::Players))
            }
            ArgumentType::GameProfile => {
                WasmCommandNode::Argument(argument(name, GameProfileArgumentType))
            }
            ArgumentType::BlockPos => {
                WasmCommandNode::Argument(argument(name, BlockPosArgumentType))
            }
            ArgumentType::Position3d => {
                WasmCommandNode::Argument(argument(name, Vec3ArgumentType::Default))
            }
            ArgumentType::Position2d => {
                WasmCommandNode::Argument(argument(name, Vec2ArgumentType::Default))
            }
            ArgumentType::BlockState => {
                WasmCommandNode::Argument(argument(name, BlockArgumentType))
            }
            ArgumentType::BlockPredicate => {
                WasmCommandNode::Argument(argument(name, BlockPredicateArgumentType))
            }
            ArgumentType::Item => WasmCommandNode::Argument(argument(name, ItemStackArgumentType)),
            ArgumentType::ItemPredicate => {
                WasmCommandNode::Argument(argument(name, ItemPredicateArgumentType))
            }
            ArgumentType::Component => {
                WasmCommandNode::Argument(argument(name, ComponentArgumentType))
            }
            ArgumentType::Rotation => {
                WasmCommandNode::Argument(argument(name, RotationArgumentType))
            }
            ArgumentType::ResourceLocation | ArgumentType::Resource(_) => {
                WasmCommandNode::Argument(argument(name, IdentifierArgumentType))
            }
            ArgumentType::EntityAnchor => {
                WasmCommandNode::Argument(argument(name, EntityAnchorArgumentType))
            }
            ArgumentType::Gamemode => {
                WasmCommandNode::Argument(argument(name, GameModeArgumentType))
            }
            ArgumentType::Difficulty => {
                WasmCommandNode::Argument(argument(name, StringArgumentType::SingleWord))
            }
            ArgumentType::Time(min) => {
                WasmCommandNode::Argument(argument(name, TimeArgumentType::new(min.unwrap_or(0))))
            }
            _ => {
                return Err(wasmtime::Error::msg(format!(
                    "Unimplemented argument type: {arg_type:?}"
                )));
            }
        };
        self.add(node)
            .map_err(|_| wasmtime::Error::msg("Failed to add argument node"))
    }

    fn then(
        &mut self,
        self_node: Resource<CommandNode>,
        node: Resource<CommandNode>,
    ) -> wasmtime::Result<()> {
        let child = self.take(node)?;
        let parent = self.get_mut(&self_node)?;
        let builder = std::mem::replace(parent, WasmCommandNode::Literal(literal("")));
        *parent = builder.then(child);
        Ok(())
    }

    fn execute_with_handler_id(
        &mut self,
        node: Resource<CommandNode>,
        handler_id: u32,
    ) -> wasmtime::Result<()> {
        let plugin = self
            .plugin
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| wasmtime::Error::msg("Plugin dropped"))?;
        let server = self
            .server
            .clone()
            .ok_or_else(|| wasmtime::Error::msg("Server not initialized"))?;

        let executor = WasmCommandExecutor {
            handler_id,
            plugin,
            server,
        };
        let resource = self.get_mut(&node)?;
        let builder = std::mem::replace(resource, WasmCommandNode::Literal(literal("")));
        *resource = builder.executes(executor);
        Ok(())
    }

    fn suggest_with_handler_id(
        &mut self,
        node: Resource<CommandNode>,
        handler_id: u32,
    ) -> wasmtime::Result<()> {
        let plugin = self
            .plugin
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| wasmtime::Error::msg("Plugin dropped"))?;
        let server = self
            .server
            .clone()
            .ok_or_else(|| wasmtime::Error::msg("Server not initialized"))?;

        let provider = WasmCommandSuggestionProvider {
            handler_id,
            plugin,
            server,
        };
        let resource = self.get_mut(&node)?;
        let builder = std::mem::replace(resource, WasmCommandNode::Literal(literal("")));
        *resource = builder.suggests(provider);
        Ok(())
    }

    fn require_with_handler_id(
        &mut self,
        _node: Resource<CommandNode>,
        _handler_id: u32,
    ) -> wasmtime::Result<()> {
        Err(wasmtime::Error::msg(
            "require_with_handler_id not implemented",
        ))
    }

    fn drop(&mut self, rep: Resource<CommandNode>) -> wasmtime::Result<()> {
        self.drop(rep)
    }
}

#[expect(clippy::too_many_lines)]
const fn map_util_locale_to_wit(locale: rocketmc_util::translation::Locale) -> Locale {
    match locale {
        rocketmc_util::translation::Locale::AfZa => Locale::AfZa,
        rocketmc_util::translation::Locale::ArSa => Locale::ArSa,
        rocketmc_util::translation::Locale::AstEs => Locale::AstEs,
        rocketmc_util::translation::Locale::AzAz => Locale::AzAz,
        rocketmc_util::translation::Locale::BaRu => Locale::BaRu,
        rocketmc_util::translation::Locale::Bar => Locale::Bar,
        rocketmc_util::translation::Locale::BeBy => Locale::BeBy,
        rocketmc_util::translation::Locale::BgBg => Locale::BgBg,
        rocketmc_util::translation::Locale::BrFr => Locale::BrFr,
        rocketmc_util::translation::Locale::Brb => Locale::Brb,
        rocketmc_util::translation::Locale::BsBa => Locale::BsBa,
        rocketmc_util::translation::Locale::CaEs => Locale::CaEs,
        rocketmc_util::translation::Locale::CsCz => Locale::CsCz,
        rocketmc_util::translation::Locale::CyGb => Locale::CyGb,
        rocketmc_util::translation::Locale::DaDk => Locale::DaDk,
        rocketmc_util::translation::Locale::DeAt => Locale::DeAt,
        rocketmc_util::translation::Locale::DeCh => Locale::DeCh,
        rocketmc_util::translation::Locale::DeDe => Locale::DeDe,
        rocketmc_util::translation::Locale::ElGr => Locale::ElGr,
        rocketmc_util::translation::Locale::EnAu => Locale::EnAu,
        rocketmc_util::translation::Locale::EnCa => Locale::EnCa,
        rocketmc_util::translation::Locale::EnGb => Locale::EnGb,
        rocketmc_util::translation::Locale::EnNz => Locale::EnNz,
        rocketmc_util::translation::Locale::EnPt => Locale::EnPt,
        rocketmc_util::translation::Locale::EnUd => Locale::EnUd,
        rocketmc_util::translation::Locale::EnUs => Locale::EnUs,
        rocketmc_util::translation::Locale::Enp => Locale::Enp,
        rocketmc_util::translation::Locale::Enws => Locale::Enws,
        rocketmc_util::translation::Locale::EoUy => Locale::EoUy,
        rocketmc_util::translation::Locale::EsAr => Locale::EsAr,
        rocketmc_util::translation::Locale::EsCl => Locale::EsCl,
        rocketmc_util::translation::Locale::EsEc => Locale::EsEc,
        rocketmc_util::translation::Locale::EsEs => Locale::EsEs,
        rocketmc_util::translation::Locale::EsMx => Locale::EsMx,
        rocketmc_util::translation::Locale::EsUy => Locale::EsUy,
        rocketmc_util::translation::Locale::EsVe => Locale::EsVe,
        rocketmc_util::translation::Locale::Esan => Locale::Esan,
        rocketmc_util::translation::Locale::EtEe => Locale::EtEe,
        rocketmc_util::translation::Locale::EuEs => Locale::EuEs,
        rocketmc_util::translation::Locale::FaIr => Locale::FaIr,
        rocketmc_util::translation::Locale::FiFi => Locale::FiFi,
        rocketmc_util::translation::Locale::FilPh => Locale::FilPh,
        rocketmc_util::translation::Locale::FoFo => Locale::FoFo,
        rocketmc_util::translation::Locale::FrCa => Locale::FrCa,
        rocketmc_util::translation::Locale::FrFr => Locale::FrFr,
        rocketmc_util::translation::Locale::FraDe => Locale::FraDe,
        rocketmc_util::translation::Locale::FurIt => Locale::FurIt,
        rocketmc_util::translation::Locale::FyNl => Locale::FyNl,
        rocketmc_util::translation::Locale::GaIe => Locale::GaIe,
        rocketmc_util::translation::Locale::GdGb => Locale::GdGb,
        rocketmc_util::translation::Locale::GlEs => Locale::GlEs,
        rocketmc_util::translation::Locale::HawUs => Locale::HawUs,
        rocketmc_util::translation::Locale::HeIl => Locale::HeIl,
        rocketmc_util::translation::Locale::HiIn => Locale::HiIn,
        rocketmc_util::translation::Locale::HrHr => Locale::HrHr,
        rocketmc_util::translation::Locale::HuHu => Locale::HuHu,
        rocketmc_util::translation::Locale::HyAm => Locale::HyAm,
        rocketmc_util::translation::Locale::IdId => Locale::IdId,
        rocketmc_util::translation::Locale::IgNg => Locale::IgNg,
        rocketmc_util::translation::Locale::IoEn => Locale::IoEn,
        rocketmc_util::translation::Locale::IsIs => Locale::IsIs,
        rocketmc_util::translation::Locale::Isv => Locale::Isv,
        rocketmc_util::translation::Locale::ItIt => Locale::ItIt,
        rocketmc_util::translation::Locale::JaJp => Locale::JaJp,
        rocketmc_util::translation::Locale::JboEn => Locale::JboEn,
        rocketmc_util::translation::Locale::KaGe => Locale::KaGe,
        rocketmc_util::translation::Locale::KkKz => Locale::KkKz,
        rocketmc_util::translation::Locale::KnIn => Locale::KnIn,
        rocketmc_util::translation::Locale::KoKr => Locale::KoKr,
        rocketmc_util::translation::Locale::Ksh => Locale::Ksh,
        rocketmc_util::translation::Locale::KwGb => Locale::KwGb,
        rocketmc_util::translation::Locale::LaLa => Locale::LaLa,
        rocketmc_util::translation::Locale::LbLu => Locale::LbLu,
        rocketmc_util::translation::Locale::LiLi => Locale::LiLi,
        rocketmc_util::translation::Locale::Lmo => Locale::Lmo,
        rocketmc_util::translation::Locale::LoLa => Locale::LoLa,
        rocketmc_util::translation::Locale::LolUs => Locale::LolUs,
        rocketmc_util::translation::Locale::LtLt => Locale::LtLt,
        rocketmc_util::translation::Locale::LvLv => Locale::LvLv,
        rocketmc_util::translation::Locale::Lzh => Locale::Lzh,
        rocketmc_util::translation::Locale::MkMk => Locale::MkMk,
        rocketmc_util::translation::Locale::MnMn => Locale::MnMn,
        rocketmc_util::translation::Locale::MsMy => Locale::MsMy,
        rocketmc_util::translation::Locale::MtMt => Locale::MtMt,
        rocketmc_util::translation::Locale::Nah => Locale::Nah,
        rocketmc_util::translation::Locale::NdsDe => Locale::NdsDe,
        rocketmc_util::translation::Locale::NlBe => Locale::NlBe,
        rocketmc_util::translation::Locale::NlNl => Locale::NlNl,
        rocketmc_util::translation::Locale::NnNo => Locale::NnNo,
        rocketmc_util::translation::Locale::NoNo => Locale::NoNo,
        rocketmc_util::translation::Locale::OcFr => Locale::OcFr,
        rocketmc_util::translation::Locale::Ovd => Locale::Ovd,
        rocketmc_util::translation::Locale::PlPl => Locale::PlPl,
        rocketmc_util::translation::Locale::PtBr => Locale::PtBr,
        rocketmc_util::translation::Locale::PtPt => Locale::PtPt,
        rocketmc_util::translation::Locale::QyaAa => Locale::QyaAa,
        rocketmc_util::translation::Locale::RoRo => Locale::RoRo,
        rocketmc_util::translation::Locale::Rpr => Locale::Rpr,
        rocketmc_util::translation::Locale::RuRu => Locale::RuRu,
        rocketmc_util::translation::Locale::RyUa => Locale::RyUa,
        rocketmc_util::translation::Locale::SahSah => Locale::SahSah,
        rocketmc_util::translation::Locale::SeNo => Locale::SeNo,
        rocketmc_util::translation::Locale::SkSk => Locale::SkSk,
        rocketmc_util::translation::Locale::SlSi => Locale::SlSi,
        rocketmc_util::translation::Locale::SoSo => Locale::SoSo,
        rocketmc_util::translation::Locale::SqAl => Locale::SqAl,
        rocketmc_util::translation::Locale::SrCs => Locale::SrCs,
        rocketmc_util::translation::Locale::SrSp => Locale::SrSp,
        rocketmc_util::translation::Locale::SvSe => Locale::SvSe,
        rocketmc_util::translation::Locale::Sxu => Locale::Sxu,
        rocketmc_util::translation::Locale::Szl => Locale::Szl,
        rocketmc_util::translation::Locale::TaIn => Locale::TaIn,
        rocketmc_util::translation::Locale::ThTh => Locale::ThTh,
        rocketmc_util::translation::Locale::TlPh => Locale::TlPh,
        rocketmc_util::translation::Locale::TlhAa => Locale::TlhAa,
        rocketmc_util::translation::Locale::Tok => Locale::Tok,
        rocketmc_util::translation::Locale::TrTr => Locale::TrTr,
        rocketmc_util::translation::Locale::TtRu => Locale::TtRu,
        rocketmc_util::translation::Locale::UkUa => Locale::UkUa,
        rocketmc_util::translation::Locale::ValEs => Locale::ValEs,
        rocketmc_util::translation::Locale::VecIt => Locale::VecIt,
        rocketmc_util::translation::Locale::ViVn => Locale::ViVn,
        rocketmc_util::translation::Locale::YiDe => Locale::YiDe,
        rocketmc_util::translation::Locale::YoNg => Locale::YoNg,
        rocketmc_util::translation::Locale::ZhCn => Locale::ZhCn,
        rocketmc_util::translation::Locale::ZhHk => Locale::ZhHk,
        rocketmc_util::translation::Locale::ZhTw => Locale::ZhTw,
        rocketmc_util::translation::Locale::ZlmArab => Locale::ZlmArab,
    }
}
