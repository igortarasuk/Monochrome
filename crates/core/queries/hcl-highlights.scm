; Written for this project: tree-sitter-hcl ships no highlight query.
(comment) @comment
(attribute (identifier) @property)
(block (identifier) @keyword)
(function_call (identifier) @function)
(string_lit) @string
(template_literal) @string
(quoted_template_start) @string
(quoted_template_end) @string
(heredoc_identifier) @string
(numeric_lit) @number
(bool_lit) @constant
(null_lit) @constant
(variable_expr (identifier) @variable)
(get_attr (identifier) @property)
["if" "else" "endif" "for" "endfor" "in"] @keyword
