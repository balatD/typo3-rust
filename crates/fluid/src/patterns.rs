//! The regular expressions of the upstream parser, byte for byte (generated from PHP).

pub const SPLIT_PATTERN_TEMPLATE_DYNAMICTAGS: &[u8] = br#"/
		(
			(?: <\/?                                      # Start dynamic tags
					(?:(?:[a-zA-Z0-9\.]*):[a-zA-Z0-9\.]+)  # A tag consists of the namespace prefix and word characters
					(?:                                   # Begin tag arguments
						\s*[a-zA-Z0-9:-]+                 # Argument Keys
						\s*
						=                                 # =
						\s*
						(?>                               # either... If we have found an argument, we will not back-track (That does the Atomic Bracket)
							"(?:\\"|[^"])*"              # a double-quoted string
							|'(?:\\'|[^'])*'        # or a single quoted string
						)\s*                              #
					)*                                    # Tag arguments can be replaced many times.
				\s*
				\/?>                                      # Closing tag
			)
			|(?:                                          # Start match CDATA section
				<!\[CDATA\[.*?\]\]>
			)
		)/xs"#;

pub const SCAN_PATTERN_TEMPLATE_VIEWHELPERTAG: &[u8] = br#"/
		^<                                                # A Tag begins with <
		(?P<NamespaceIdentifier>[a-zA-Z0-9\.]*):         # Then comes the Namespace prefix followed by a :
		(?P<MethodIdentifier>                             # Now comes the Name of the ViewHelper
			[a-zA-Z0-9\.]+
		)
		(?P<Attributes>                                   # Begin Tag Attributes
			(?:                                           # A tag might have multiple attributes
				\s*
				[a-zA-Z0-9:-]+                            # The attribute name
				\s*
				=                                         # =
				\s*
				(?>                                       # either... # If we have found an argument, we will not back-track (That does the Atomic Bracket)
					"(?:\\"|[^"])*"                      # a double-quoted string
					|'(?:\\'|[^'])*'                # or a single quoted string
				)                                         #
				\s*
			)*
		)                                                 # End Tag Attributes
		\s*
		(?P<Selfclosing>\/?)                              # A tag might be selfclosing
		>$/x"#;

pub const SCAN_PATTERN_TEMPLATE_CLOSINGVIEWHELPERTAG: &[u8] =
    br#"/^<\/(?P<NamespaceIdentifier>[a-zA-Z0-9\.]*):(?P<MethodIdentifier>[a-zA-Z0-9\.]+)\s*>$/"#;

pub const SPLIT_PATTERN_TAGARGUMENTS: &[u8] = br#"/
		(?:                                              #
			\s*                                          #
			(?P<Argument>                                # The attribute name
				[a-zA-Z0-9:-]+                           #
			)                                            #
			\s*                                          #
			=                                            # =
			\s*                                          #
			(?>                                          # If we have found an argument, we will not back-track (That does the Atomic Bracket)
				(?P<ValueQuoted>                         # either...
					(?:"(?:\\"|[^"])*")                 # a double-quoted string
					|(?:'(?:\\'|[^'])*')           # or a single quoted string
				)
			)\s*
		)
		/xs"#;

pub const SCAN_PATTERN_CDATA: &[u8] = br#"/^<!\[CDATA\[(?P<CDataContent>.*?)\]\]>$/s"#;

pub const SPLIT_PATTERN_SHORTHANDSYNTAX: &[u8] = br#"/
		(
			{                                 # Start of shorthand syntax
				(?:                           # Shorthand syntax is either composed of...
					[a-zA-Z0-9\|\->_:=,.()*+\^\/\%] # Various characters including math operations
					|"(?:\\"|[^"])*"         # Double-quoted strings
					|'(?:\\'|[^'])*'    # Single-quoted strings
					|(?R)                     # Other shorthand syntaxes inside, albeit not in a quoted string
					|\s+                      # Spaces
				)+
			}                                 # End of shorthand syntax
		)/x"#;

pub const SPLIT_PATTERN_SHORTHANDSYNTAX_IN_CDATA: &[u8] = br#"/
    (
        {{{                               # Start of shorthand syntax
            (?:                           # Shorthand syntax is either composed of...
                [a-zA-Z0-9\|\->_:=,.()*+\^\/\%] # Various characters including math operations
                |"(?:\\"|[^"])*"         # Double-quoted strings
                |'(?:\\'|[^'])*'    # Single-quoted strings
                |(?R)                     # Other shorthand syntaxes inside, albeit not in a quoted string
                |\s+                      # Spaces
            )+
        }}}                               # End of shorthand syntax
    )/x"#;

pub const SCAN_PATTERN_SHORTHANDSYNTAX_OBJECTACCESSORS: &[u8] = br#"/
		^{                                                  # Start of shorthand syntax
			                                                # A shorthand syntax is either...
			(?P<Object>[a-zA-Z0-9_\-\.\{\}]*)                 # ... an object accessor
			\s*(?P<Delimiter>(?:->|\|)?)\s*

			(?P<ViewHelper>                                 # ... a ViewHelper
				[a-zA-Z0-9\.]+                             # Namespace prefix of ViewHelper (as in $SCAN_PATTERN_TEMPLATE_VIEWHELPERTAG)
				:
				[a-zA-Z0-9\.]+                             # Method Identifier (as in $SCAN_PATTERN_TEMPLATE_VIEWHELPERTAG)
				\(                                          # Opening parameter brackets of ViewHelper
					(?P<ViewHelperArguments>                # Start submatch for ViewHelper arguments. This is taken from $SCAN_PATTERN_SHORTHANDSYNTAX_ARRAYS
						(?:
							\s*[a-zA-Z0-9\-_]+              # The keys of the array
							\s*[:=]\s*                      # Key|Value delimiter : or =
							(?:                             # Possible value options:
								"(?:\\"|[^"])*"            # Double qouoted string
								|'(?:\\'|[^'])*'      # Single quoted string
								|[a-zA-Z0-9\-_.]+           # variable identifiers
								|{(?P>ViewHelperArguments)} # Another sub-array
							)                               # END possible value options
							\s*,?\s*                        # There might be a , to seperate different parts of the array
						)*                                  # The above cycle is repeated for all array elements
					)                                       # End ViewHelper Arguments submatch
				\)                                          # Closing parameter brackets of ViewHelper
			)?
			(?P<AdditionalViewHelpers>                      # There can be more than one ViewHelper chained, by adding more -> and the ViewHelper (recursively)
				(?:
					\s*(?:->|\|)\s*
					(?P>ViewHelper)
				)*
			)
		}$/x"#;

pub const SPLIT_PATTERN_SHORTHANDSYNTAX_VIEWHELPER: &[u8] = br#"/

		(?P<NamespaceIdentifier>[a-zA-Z0-9\.]+)    # Namespace prefix of ViewHelper (as in $SCAN_PATTERN_TEMPLATE_VIEWHELPERTAG)
		:
		(?P<MethodIdentifier>[a-zA-Z0-9\.]+)
		\(                                          # Opening parameter brackets of ViewHelper
			(?P<ViewHelperArguments>                # Start submatch for ViewHelper arguments. This is taken from $SCAN_PATTERN_SHORTHANDSYNTAX_ARRAYS
				(?:
					\s*[a-zA-Z0-9\-_]+              # The keys of the array
					\s*[:=]\s*                      # Key|Value delimiter : or =
					(?:                             # Possible value options:
						"(?:\\"|[^"])*"            # Double qouoted string
						|'(?:\\'|[^'])*'      # Single quoted string
						|[a-zA-Z0-9\-_.]+           # variable identifiers
						|{(?P>ViewHelperArguments)} # Another sub-array
					)                               # END possible value options
					\s*,?\s*                        # There might be a , to seperate different parts of the array
				)*                                  # The above cycle is repeated for all array elements
			)                                       # End ViewHelper Arguments submatch
		\)                                          # Closing parameter brackets of ViewHelper
		/x"#;

pub const SCAN_PATTERN_SHORTHANDSYNTAX_ARRAYS: &[u8] = br#"/^
		(?P<Recursion>                                             # Start the recursive part of the regular expression - describing the array syntax
			{                                                      # Each array needs to start with {
				(?P<Array>                                         # Start sub-match
					(?:
						\s*(
							[a-zA-Z0-9\-_]+                       # Unquoted key
							|"(?:\\"|[^"])+"                      # Double quoted key, supporting more characters like dots and square brackets
							|'(?:\\'|[^'])+'                 # Single quoted key, supporting more characters like dots and square brackets
						)
						\s*[:=]\s*                                 # Key|Value delimiter : or =
						(?:                                        # Possible value options:
							"(?:\\"|[^"])*"                       # Double quoted string
							|'(?:\\'|[^'])*'                 # Single quoted string
							|[a-zA-Z0-9\-_.]+                      # variable identifiers
							|(?P>Recursion)                        # Another sub-array
						)                                          # END possible value options
						\s*,?\s*                                   # There might be a , to separate different parts of the array
					)*                                             # The above cycle is repeated for all array elements
				)                                                  # End array sub-match
			}                                                      # Each array ends with }
		)$/x"#;

pub const SCAN_PATTERN_SHORTHANDSYNTAX_IN_CDATA: &[u8] = br#"/^{{(?P<ExpressionVariable>.*?)}}$/"#;

pub const SPLIT_PATTERN_SHORTHANDSYNTAX_ARRAY_PARTS: &[u8] = br#"/
		(?P<ArrayPart>                                                      # Start sub-match of one key and value pair
			(?P<Key>                                                        # The arry key
				 [a-zA-Z0-9_-]+                                             # Unquoted
				|"(?:\\"|[^"])+"                                          # Double quoted
				|'(?:\\'|[^'])+'                                      # Single quoted
			)
			\s*[:=]\s*                                                    # Key|Value delimiter : or =
			(?:                                                             # BEGIN Possible value options
				(?P<QuotedString>                                           # Quoted string
					 "(?:\\"|[^"])*"
					|'(?:\\'|[^'])*'
				)
				|(?P<VariableIdentifier>
					(?:(?=[^,{}\.]*[a-zA-Z])[a-zA-Z0-9_-]*)                 # variable identifiers must contain letters (otherwise they are hardcoded numbers)
					(?:\.[a-zA-Z0-9_-]+)*                                  # but in sub key access only numbers are fine (foo.55)
				)
				|(?P<Number>[0-9]+(?:\.[0-9]+)?)                           # A hardcoded Number (also possibly with decimals)
				|\{\s*(?P<Subarray>(?:(?P>ArrayPart)\s*,?\s*)+)\s*\}  # Another sub-array
			)                                                               # END possible value options
		)\s*(?=\z|,|\})                                                  # An array part sub-match ends with either a comma, a closing curly bracket or end of string
	/x"#;

pub const BOOLEAN_TOKENS: &[u8] = br#"/
			\s*(
				\\'
			|
				\"
			|
				['"]
			|
				[_A-Za-z0-9\.\{\}\-\\]+
			|
				\=\=\=
			|
				\=\=
			|
				!\=\=
			|
				!\=
			|
				<\=
			|
				>\=
			|
				<
			|
				>
			|
				%
			|
				\|\|
			|
			    [aA][nN][dD]
			|
				&&
			|
			    [oO][rR]
			|
				.?
			)\s*
	/xsu"#;

pub const CASTING_DETECTION: &[u8] = br#"/
		(
			{                                # Start of shorthand syntax
				(?:                          # Math expression is composed of...
					[_a-zA-Z0-9.]+            # Template variable object access path
					[\s]+as[\s]+             # A single space, then "as", then a single space
					[_a-zA-Z0-9.\s]+          # Casting-to-type side
				)
			}                                # End of shorthand syntax
		)/x"#;

pub const MATH_DETECTION: &[u8] = br#"/
		(
			{                                # Start of shorthand syntax
                \s*                          # Allow whitespace before expression
				(?:                          # Math expression is composed of...
					[_a-zA-Z0-9\.]+(?:[\s]*[*+\^\/\%\-]{1}[\s]*[_a-zA-Z0-9\.]+)+   # Various math expressions left and right sides with any spaces
					|(?R)                    # Other expressions inside
				)+
                \s*                          # Allow whitespace after expression
			}                                # End of shorthand syntax
		)/x"#;

pub const TERNARY_DETECTION: &[u8] = br#"/
		(
			{                                                               # Start of shorthand syntax
				(?:                                                         # Math expression is composed of...
					[\!_a-zA-Z0-9.\(\)\!\|\&\''\"\=\<\>\%\s\{\}\:\,]+    # Check variable side
					[\s]?\?[\s]?
					[_a-zA-Z0-9.\s'\"\.]*                                  # Then variable side, optional
					[\s]?:[\s]?
					[_a-zA-Z0-9.\s'\"\.]+                                  # Else variable side
				)
			}                                                               # End of shorthand syntax
		)/x"#;

pub const TERNARY_VARIABLES: &[u8] = br#"/[^'_a-zA-Z0-9\.\\]{0,1}([_a-zA-Z0-9\.\\]*)[^']{0,1}/"#;

pub const NAMESPACE_DECLARATION: &[u8] = br#"/(?<!\\){namespace\s*(?P<identifier>[a-zA-Z\*]+[a-zA-Z0-9\.\*]*)\s*(=\s*(?P<phpNamespace>(?:[A-Za-z0-9\.]+|Tx)(?:\\\w+)+)\s*)?}/m"#;

pub const ESCAPING_MODIFIER: &[u8] =
    br#"/{(escaping|escapingEnabled)\s*=*\s*(true|false|on|off)\s*}/i"#;
