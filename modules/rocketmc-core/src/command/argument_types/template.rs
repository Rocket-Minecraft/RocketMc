use rocketmc_command::argument_types::FromStringReader;
use rocketmc_command::argument_types::argument_type::{ArgumentType, JavaClientArgumentType};
use rocketmc_command::context::command_context::CommandContext;
use rocketmc_command::errors::command_syntax_error::CommandSyntaxError;
use rocketmc_command::source::CommandSource;
use rocketmc_command::string_reader::StringReader;
use rocketmc_command::suggestion::suggestions::{Suggestions, SuggestionsBuilder};
use rocketmc_protocol::java::client::play::SuggestionProviders;
use rocketmc_util::identifier::Identifier;

pub struct TemplateNameArgumentType;

impl<S: CommandSource> ArgumentType<S> for TemplateNameArgumentType {
    type Item = String;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Item, CommandSyntaxError> {
        let identifier = Identifier::from_reader(reader)?;
        Ok(identifier.path().to_string())
    }

    fn list_suggestions(
        &self,
        _context: &CommandContext<S>,
        builder: SuggestionsBuilder,
    ) -> Suggestions {
        let names = rocketmc_world::generation::structure::template::all_template_names();
        builder
            .filter_and_suggest_iter(names.iter().map(|n| format!("minecraft:{n}")))
            .build()
    }

    fn client_side_parser(&'_ self) -> JavaClientArgumentType {
        JavaClientArgumentType::ResourceLocation
    }

    fn override_suggestion_providers(&self) -> Option<SuggestionProviders> {
        Some(SuggestionProviders::AskServer)
    }

    fn examples(&self) -> Vec<String> {
        vec!["igloo/top".to_string()]
    }
}
