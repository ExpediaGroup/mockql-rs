hljs.registerLanguage('rhai', (hljs) => ({
    keywords: {
        keyword: 'let const fn if else for in while loop do until break continue return switch throw try catch import as export private',
        literal: 'true false',
    },
    contains: [
        hljs.C_LINE_COMMENT_MODE, hljs.C_BLOCK_COMMENT_MODE,
        hljs.QUOTE_STRING_MODE, hljs.APOS_STRING_MODE, hljs.C_NUMBER_MODE,
        { className: 'string', begin: /`/, end: /`/, contains: [
            { className: 'variable', begin: /\$\{/, end: /\}/ },
        ] },
        { className: 'title', begin: /\b[A-Za-z_]\w*(?=\s*\()/ },
        { className: 'attr', begin: /\b[A-Za-z_]\w*(?=\s*:(?!:))/ },
        { className: 'params', begin: /\|[\w, ]+\|/ },
    ],
}));

hljs.registerLanguage('graphql', (hljs) => ({
    contains: [
        hljs.HASH_COMMENT_MODE,
        { className: 'string', begin: /"""/, end: /"""/ },
        hljs.QUOTE_STRING_MODE, hljs.C_NUMBER_MODE,
        { className: 'built_in', begin: /@[A-Za-z_]\w*/ },
        { className: 'variable', begin: /\$[A-Za-z_]\w*/ },
        { className: 'attr', begin: /\b[A-Za-z_]\w*(?=\s*:)/ },
        { className: 'keyword', begin: /\b(query|mutation|subscription|fragment|on|schema|type|interface|implements|input|enum|union|scalar|directive|extend|repeatable)\b/ },
        { className: 'literal', begin: /\b(true|false|null)\b/ },
        { className: 'name', begin: /\b[A-Z]\w*/ },
        { className: 'title', begin: /\b[a-z_]\w*/ },
    ],
}));

// mdBook runs its built-in highlighter before additional scripts.
document.querySelectorAll('pre code.language-rhai, pre code.language-graphql')
    .forEach(block => hljs.highlightBlock(block));
