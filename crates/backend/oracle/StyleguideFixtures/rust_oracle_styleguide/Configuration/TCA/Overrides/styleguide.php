<?php

declare(strict_types=1);

defined('TYPO3') or die();

foreach (array_keys($GLOBALS['TCA']) as $table) {
    if (str_starts_with($table, 'tx_styleguide_')) {
        // The icon of the extension is no core icon, its inline markup needs the SVG sanitizer
        unset($GLOBALS['TCA'][$table]['ctrl']['iconfile']);
        $GLOBALS['TCA'][$table]['ctrl']['typeicon_classes'] = ['default' => 'mimetypes-x-content-text'];
    }
}
$GLOBALS['TCA']['tx_styleguide_elements_basic']['types']['0']['showitem'] = '
    --div--;color,
        color_1, color_2, color_3, color_4, color_5, color_palpreset,
    --div--;password,
        password_1, password_2, password_3, password_4, password_5, password_6, password_7, password_8, password_9,
    --div--;json and uuid,
        json_1, json_2, uuid_1, uuid_2, uuid_3,
    --div--;itemsProcFunc,
        radio_5,
';
$GLOBALS['TCA']['tx_styleguide_elements_basic']['columns']['password_1']['config']['passwordPolicy'] = 'default';
$GLOBALS['TCA']['tx_styleguide_elements_basic']['columns']['password_4']['config']['fieldControl']['passwordGenerator']['options']['passwordPolicy'] = 'default';
$GLOBALS['TCA']['tx_styleguide_elements_basic']['columns']['json_2']['config']['enableCodeEditor'] = false;
$GLOBALS['TCA']['tx_styleguide_elements_select']['types']['0']['showitem'] = 'flex_1';
// Country fields are not ported
$GLOBALS['TCA']['tx_styleguide_elements_select']['columns']['flex_1']['config']['ds'] = preg_replace(
    '#<sCountry>.*</sCountry>#s',
    '',
    $GLOBALS['TCA']['tx_styleguide_elements_select']['columns']['flex_1']['config']['ds']
);
// Section containers, fields with display conditions and a field editors have to be
// allowed to edit
$GLOBALS['TCA']['tx_styleguide_flex']['columns']['flex_1']['config']['ds'] = '
<T3DataStructure>
    <sheets>
        <sConditions>
            <ROOT>
                <sheetTitle>Conditions</sheetTitle>
                <sheetDescription>Description of the sheet</sheetDescription>
                <sheetShortDescr>Short description</sheetShortDescr>
                <type>array</type>
                <el>
                    <switch>
                        <label>Switch</label>
                        <onChange>reload</onChange>
                        <exclude>1</exclude>
                        <config>
                            <type>check</type>
                        </config>
                    </switch>
                    <shown>
                        <label>Shown</label>
                        <displayCond>FIELD:switch:=:1</displayCond>
                        <config>
                            <type>input</type>
                        </config>
                    </shown>
                    <hidden>
                        <label>Hidden</label>
                        <displayCond>FIELD:sConditions.switch:=:0</displayCond>
                        <config>
                            <type>input</type>
                        </config>
                    </hidden>
                    <page>
                        <label>Page</label>
                        <config>
                            <type>group</type>
                            <allowed>pages</allowed>
                            <maxitems>1</maxitems>
                        </config>
                    </page>
                    <category>
                        <label>Category</label>
                        <config>
                            <type>category</type>
                        </config>
                    </category>
                </el>
            </ROOT>
        </sConditions>
        <sHidden>
            <ROOT>
                <sheetTitle>Hidden sheet</sheetTitle>
                <displayCond>FIELD:sConditions.switch:=:0</displayCond>
                <type>array</type>
                <el>
                    <input>
                        <label>Input</label>
                        <config>
                            <type>input</type>
                        </config>
                    </input>
                </el>
            </ROOT>
        </sHidden>
        <sSection>
            <ROOT>
                <sheetTitle>Section</sheetTitle>
                <type>array</type>
                <el>
                    <section>
                        <title>Section</title>
                        <type>array</type>
                        <section>1</section>
                        <el>
                            <container>
                                <type>array</type>
                                <title>Container</title>
                                <el>
                                    <choice>
                                        <label>Choice</label>
                                        <config>
                                            <type>select</type>
                                            <renderType>selectSingle</renderType>
                                            <items>
                                                <numIndex index="0">
                                                    <label>One</label>
                                                    <value>1</value>
                                                </numIndex>
                                                <numIndex index="1">
                                                    <label>Two</label>
                                                    <value>2</value>
                                                </numIndex>
                                            </items>
                                        </config>
                                    </choice>
                                    <conditional>
                                        <label>Conditional</label>
                                        <displayCond>FIELD:parentRec.pid:>:1</displayCond>
                                        <config>
                                            <type>input</type>
                                            <default>Default value</default>
                                        </config>
                                    </conditional>
                                </el>
                            </container>
                        </el>
                    </section>
                </el>
            </ROOT>
        </sSection>
    </sheets>
</T3DataStructure>
';
// Editors have to be allowed to hide file references
$GLOBALS['TCA']['sys_file_reference']['columns']['hidden']['exclude'] = true;
