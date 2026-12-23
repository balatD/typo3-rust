<?php

declare(strict_types=1);

// One field for every restriction FormEngine and the DataHandler apply to editors

$input = static fn(array $more = []): array => $more + ['label' => 'Input', 'config' => ['type' => 'input']];
$tree = static fn(array $config): array => ['label' => 'Tree', 'config' => $config + [
    'type' => 'select',
    'renderType' => 'selectTree',
    'foreign_table' => 'pages',
    'authMode' => 'explicitAllow',
    'treeConfig' => ['parentField' => 'pid'],
]];

return [
    'ctrl' => [
        'title' => 'Permissions',
        'label' => 'title',
        'delete' => 'deleted',
        'sortby' => 'sorting',
        'languageField' => 'sys_language_uid',
        'transOrigPointerField' => 'l10n_parent',
        'enablecolumns' => ['disabled' => 'hidden'],
        'typeicon_classes' => ['default' => 'mimetypes-x-content-text'],
        'rootLevel' => -1,
        'security' => [
            'ignoreRootLevelRestriction' => true,
            'ignorePageTypeRestriction' => true,
        ],
    ],
    'types' => [
        '0' => ['showitem' => '
            sys_language_uid, hidden, title, excluded, allowed, disabled, admin_only, auth, tree_static, tree_foreign, page,
            link_page, link_hidden_page, link_record, link_hidden_record, flex, files, pages, children, forbidden_children
        '],
    ],
    'columns' => [
        'hidden' => ['label' => 'Hidden', 'exclude' => true, 'config' => ['type' => 'check']],
        'title' => $input(),
        'excluded' => $input(['exclude' => true]),
        'allowed' => $input(['exclude' => true]),
        'disabled' => $input(),
        'admin_only' => $input(['exclude' => true, 'displayCond' => 'HIDE_FOR_NON_ADMINS']),
        'auth' => ['label' => 'Auth mode', 'config' => [
            'type' => 'select',
            'renderType' => 'selectSingle',
            'authMode' => 'explicitAllow',
            'items' => [
                ['label' => 'Allowed', 'value' => 'a'],
                ['label' => 'Forbidden', 'value' => 'b'],
            ],
        ]],
        'tree_static' => $tree(['items' => [['label' => 'Forbidden', 'value' => 7]], 'foreign_table_where' => ' AND 1=0']),
        'tree_foreign' => $tree([]),
        'page' => ['label' => 'Page', 'config' => [
            'type' => 'select',
            'renderType' => 'selectSingle',
            'foreign_table' => 'pages',
        ]],
        'link_page' => ['label' => 'Link', 'config' => ['type' => 'link']],
        'link_hidden_page' => ['label' => 'Link', 'config' => ['type' => 'link']],
        'link_record' => ['label' => 'Link', 'config' => ['type' => 'link']],
        'link_hidden_record' => ['label' => 'Link', 'config' => ['type' => 'link']],
        'flex' => ['label' => 'Flex', 'config' => ['type' => 'flex', 'ds' => '
            <T3DataStructure>
                <sheets>
                    <sDEF>
                        <ROOT>
                            <type>array</type>
                            <el>
                                <allowed>
                                    <label>Allowed</label>
                                    <exclude>1</exclude>
                                    <config><type>input</type></config>
                                </allowed>
                                <forbidden>
                                    <label>Forbidden</label>
                                    <exclude>1</exclude>
                                    <config><type>input</type></config>
                                </forbidden>
                                <free>
                                    <label>Not excluded</label>
                                    <config><type>input</type></config>
                                </free>
                                <section>
                                    <title>Section</title>
                                    <type>array</type>
                                    <section>1</section>
                                    <el>
                                        <container>
                                            <type>array</type>
                                            <title>Container</title>
                                            <el>
                                                <input>
                                                    <label>Input</label>
                                                    <config><type>input</type></config>
                                                </input>
                                            </el>
                                        </container>
                                    </el>
                                </section>
                            </el>
                        </ROOT>
                    </sDEF>
                    <other>
                        <ROOT>
                            <sheetTitle>Same field name in another sheet</sheetTitle>
                            <type>array</type>
                            <el>
                                <allowed>
                                    <label>Forbidden</label>
                                    <exclude>1</exclude>
                                    <config><type>input</type></config>
                                </allowed>
                                <free>
                                    <label>Not excluded</label>
                                    <config><type>input</type></config>
                                </free>
                            </el>
                        </ROOT>
                    </other>
                </sheets>
            </T3DataStructure>
        ']],
        'files' => ['label' => 'Files', 'config' => ['type' => 'file']],
        'pages' => ['label' => 'Pages', 'config' => ['type' => 'inline', 'foreign_table' => 'pages']],
        'children' => ['label' => 'Children', 'config' => ['type' => 'inline', 'foreign_table' => 'tx_rustoracle_permissions']],
        'forbidden_children' => ['label' => 'Children', 'config' => ['type' => 'inline', 'foreign_table' => 'tx_styleguide_inline_11_child']],
    ],
];
