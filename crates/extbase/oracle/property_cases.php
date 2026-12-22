<?php

/*
 * Cases of the property mapper: [source, target type, configuration], see convert() in
 * PropertyOracleTest.php. Without configuration the mapper builds its default.
 */

use TYPO3\CMS\Core\Country\Country;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;
use TYPO3\CMS\Extbase\Property\TypeConverter\ArrayConverter;
use TYPO3\CMS\Extbase\Property\TypeConverter\CountryConverter;
use TYPO3\CMS\Extbase\Property\TypeConverter\DateTimeConverter;
use TYPO3\CMS\Extbase\Property\TypeConverter\FloatConverter;
use TYPO3\CMS\Extbase\Property\TypeConverter\ObjectConverter;
use TYPO3\CMS\Extbase\Property\TypeConverter\PersistentObjectConverter;
use TYPO3Rust\ExtbaseOracle as Own;
use TYPO3Tests\TypeConverterTest\Domain\Model as Animals;

$all = [['allowAllProperties', '']];
$create = static fn(string $path = ''): array => ['option', $path, PersistentObjectConverter::class, PersistentObjectConverter::CONFIGURATION_CREATION_ALLOWED, true];
$modify = static fn(string $path = ''): array => ['option', $path, PersistentObjectConverter::class, PersistentObjectConverter::CONFIGURATION_MODIFICATION_ALLOWED, true];
$allow = static fn(string $path, string ...$names): array => ['allowProperties', $path, ...$names];
$override = ['option', '', ObjectConverter::class, ObjectConverter::CONFIGURATION_OVERRIDE_TARGET_TYPE_ALLOWED, true];
$dateFormat = static fn(mixed $format): array => [['option', '', DateTimeConverter::class, 'dateFormat', $format]];
$date = static fn(string $text, string $format): array => [$text, \DateTime::class, $dateFormat($format)];

$cases = [];

// Scalars
foreach (['', '0', '1', '12', '-7', '+7', ' 12', '12 ', '012', '1.5', '1e3', '12abc', 'abc', '0x1A', '9223372036854775808', "1\0", null, 0, 5, -3, 1.5, 0.0, 1e20, true, false, [], ['a' => 'b'], ['']] as $source) {
    foreach (['int', 'integer', 'float', 'double', 'bool', 'boolean', 'string', 'array'] as $type) {
        $cases['scalar ' . json_encode($source, JSON_PARTIAL_OUTPUT_ON_ERROR) . (is_float($source) ? 'f' : '') . ' to ' . $type] = [$source, $type];
    }
}
$cases['float separators'] = ['1.234,56', 'float', [
    ['option', '', FloatConverter::class, 'thousandsSeparator', '.'],
    ['option', '', FloatConverter::class, 'decimalPoint', ','],
]];
$cases['float separators replace in order'] = ['1,234.56', 'float', [
    ['options', '', FloatConverter::class, ['thousandsSeparator' => ',', 'decimalPoint' => '.']],
]];
$cases['float only separators'] = [',', 'float', [['option', '', FloatConverter::class, 'thousandsSeparator', ',']]];
foreach ([[',', null, null], [',', true, null], [',', false, 2], [',', true, 2], [',', null, -1], [',', null, 1], [';', null, null], [5, null, null]] as $i => [$delimiter, $removeEmpty, $limit]) {
    $calls = [['option', '', ArrayConverter::class, ArrayConverter::CONFIGURATION_DELIMITER, $delimiter]];
    if ($removeEmpty !== null) {
        $calls[] = ['option', '', ArrayConverter::class, ArrayConverter::CONFIGURATION_REMOVE_EMPTY_VALUES, $removeEmpty];
    }
    if ($limit !== null) {
        $calls[] = ['option', '', ArrayConverter::class, ArrayConverter::CONFIGURATION_LIMIT, $limit];
    }
    $cases['array delimiter ' . $i] = ['foo, bar ,, baz', 'array', $calls];
}

// Types without converter or class
$cases['object type'] = [['a' => 1], 'object'];
$cases['mixed type'] = ['x', 'mixed'];
$cases['empty type'] = ['x', ''];
$cases['boolean to class'] = [false, Animals\Cat::class];
$cases['float to entity'] = [1.5, Own\Account::class];
$cases['immutable date'] = ['2020-01-01T00:00:00+00:00', \DateTimeImmutable::class];

// Enums
foreach (['low', 'High', 'high', 'LOW', '', 'x', 1, 0, '1', '2', 2.0, 'Small', 'Hearts', null, ['low']] as $source) {
    foreach ([Own\Grade::class, Own\Size::class, Own\Suit::class] as $enum) {
        $cases['enum ' . json_encode($source) . (is_float($source) ? 'f' : '') . ' to ' . $enum] = [$source, $enum];
    }
}

// Countries
foreach (['DE', 'de', 'XX', '', 'DEU', 'CI', 'HK'] as $code) {
    $cases['country ' . $code] = [$code, Country::class];
    foreach (['alpha2IsoCode', 'alpha3IsoCode', 'other'] as $by) {
        $cases['country ' . $code . ' by ' . $by] = [$code, Country::class, [['option', '', CountryConverter::class, CountryConverter::CONFIGURATION_FROM, $by]]];
    }
}

// Dates
$cases['date default'] = ['2019-12-07T19:07:02+00:00', \DateTime::class];
$cases['date default, offset'] = ['2019-12-07T19:07:02+05:30', \DateTime::class];
$cases['date default, wrong'] = ['2019-12-07', \DateTime::class];
$cases['date default, no text'] = ['foo', \DateTime::class];
$cases['date empty'] = ['', \DateTime::class];
$cases['date null'] = [null, \DateTime::class];
$cases['date integer'] = [0, \DateTime::class];
$cases['date integer with format'] = [1575745622, \DateTime::class, $dateFormat('U')];
$cases['date negative timestamp'] = $date('-86400', 'U');
$cases['date NUL byte'] = ["2019-12-07\0", \DateTime::class, $dateFormat('!Y-m-d')];
$cases['date NUL byte in front of ignored text'] = ["2019-12-07\0", \DateTime::class, $dateFormat('!Y-m-d+')];
$cases['date boolean'] = [true, \DateTime::class];
$cases['date format array'] = ['x', \DateTime::class, $dateFormat([])];
$cases['date format integer'] = ['x', \DateTime::class, $dateFormat(5)];
foreach ([
    ['2019-12-07', 'Y-m-d'], ['2019-12-07', '!Y-m-d'], ['2019-12-07', 'Y-m-d|'], ['2019-02-30', '!Y-m-d'], ['2019-13-01', '!Y-m-d'],
    ['19-1-2', '!y-n-j'], ['69-1-2', '!y-n-j'], ['70-1-2', '!y-n-j'], ['19-12-07', '!Y-m-d'], ['2019-12-07x', '!Y-m-d'],
    ['2019-12-07 rest', '!Y-m-d+'], ['2019-12', '!Y-m-d'], ['2019-12-07', '!Y-m-d H:i'], ['07.12.2019', '!d.m.Y'], ['7.1.2019', '!d.m.Y'],
    ['07.12.2019 10:20', '!d.m.Y H:i'], ['07.12.2019 10:2', '!d.m.Y H:i'], ['07.12.2019 9:20', 'd.m.Y G:i'], ['07.12.2019 24:60', '!d.m.Y H:i'],
    ['10:20', '!H:i'], ['10:20', 'Y-m-d|H:i'], ['12:30 am', '!h:i a'], ['12:30 PM', '!h:i A'], ['1:30 p.m.', '!g:i a'], ['13:30 pm', '!h:i a'], ['pm 1', '!a h'],
    ['Sat, 07 Dec 2019 19:15:45 GMT', 'D, d M Y H:i:s \G\M\T'], ['Mon, 07 Dec 2019', '!D, d M Y'], ['Saturday 7 December 2019', '!l j F Y'],
    ['1st March 2020', '!jS F Y'], ['3 March 2020', '!jS F Y'], ['7 foo 2020', '!j F Y'], ['7 sept 2020', '!j M Y'],
    ['2019/12/07', '!Y#m#d'], ['2019_12_07', '!Y#m#d'], ['2019-12-07', '!Y?m?d'], ['ab 2019-12-07', '!* Y-m-d'], ['2019  12', '!Y m'], ['201912', '!Y m'],
    ['2019-12-07 +0200', '!Y-m-d O'], ['2019-12-07 -03:30', '!Y-m-d P'], ['2019-12-07 +2', '!Y-m-d T'], ['2019-12-07 UTC', '!Y-m-d e'], ['2019-12-07 +99:00', '!Y-m-d P'], ['2019-12-07 /', '!Y-m-d P'],
    ['1575745622', 'U'], ['x', 'U'], ['a-b', '!\a-\b'], ['a-c', '!\a-\b'], ['12', '!d\\'], ['2019-12-07 10:20:30.000000', '!Y-m-d H:i:s.u'],
] as [$text, $format]) {
    $cases['date ' . $text . ' as ' . $format] = $date($text, $format);
}
foreach ([
    ['date' => '2019-12-07T19:07:02+00:00'],
    ['date' => 1575745622, 'dateFormat' => 'U'],
    ['date' => '2019-12-12', 'dateFormat' => '!Y-m-d'],
    ['date' => '2019-12-12', 'dateFormat' => ''],
    ['date' => '', 'dateFormat' => '!Y-m-d'],
    ['date' => null],
    ['date' => ['x']],
    ['day' => '12', 'month' => '12', 'year' => '2019', 'dateFormat' => '!Y-m-d'],
    ['day' => '1', 'month' => '2', 'year' => '2019', 'dateFormat' => '!Y-n-j'],
    ['day' => '1', 'month' => '2', 'year' => '2019', 'dateFormat' => '!Y-m-d'],
    ['day' => '0', 'month' => '1', 'year' => '1'],
    ['day' => '1', 'month' => '0', 'year' => '1'],
    ['day' => '1', 'month' => '1', 'year' => '0'],
    ['day' => '-1', 'month' => '1', 'year' => '2019'],
    ['day' => '1', 'month' => '1'],
    ['day' => 'x', 'month' => '1', 'year' => '2019'],
    ['day' => '12', 'month' => '12', 'year' => '2019', 'hour' => '15', 'minute' => '5', 'second' => '54', 'dateFormat' => 'Y-m-d'],
    ['day' => '12', 'month' => '12', 'year' => '2019', 'hour' => '15', 'dateFormat' => 'Y-m-d'],
    ['date' => '2019-12-12', 'minute' => '75', 'dateFormat' => 'Y-m-d'],
    ['date' => '2019-12-12', 'hour' => 'x', 'dateFormat' => 'Y-m-d'],
    ['date' => '2019-12-07 19:07:02', 'timezone' => '-11:00', 'dateFormat' => 'Y-m-d H:i:s'],
    ['date' => '2019-12-07 19:07:02', 'timezone' => 'UTC', 'dateFormat' => 'Y-m-d H:i:s'],
    ['date' => '2019-12-07 19:07:02', 'timezone' => '', 'dateFormat' => 'Y-m-d H:i:s'],
    ['date' => '2019-12-07 19:07:02', 'timezone' => "+01:00\0", 'dateFormat' => 'Y-m-d H:i:s'],
    ['date' => '2019-12-07T19:07:02+00:00', 'timezone' => '-11:00'],
    [],
] as $source) {
    $cases['date of ' . json_encode($source)] = [$source, \DateTime::class];
}

// Objects that are not persisted: upstream's ObjectConverterTest and ObjectStorageConverterTest
$asString = ['option', 'name', ObjectConverter::class, ObjectConverter::CONFIGURATION_TARGET_TYPE, 'string'];
foreach ([Own\PublicName::class, Own\ConstructorName::class, Own\SetterName::class, Own\Nothing::class, Own\EmptyConstructor::class, Own\UntypedConstructor::class, Own\UntypedSetter::class, Own\HiddenName::class, Own\OptionalArgument::class, Own\MandatoryArgument::class] as $class) {
    $cases['object ' . $class] = [['name' => 'foo'], $class, $all];
    $cases['object with type ' . $class] = [['name' => 'foo'], $class, [...$all, $asString]];
    $cases['object empty ' . $class] = [[], $class, $all];
    $cases['object default configuration ' . $class] = [['name' => 'foo'], $class];
    $cases['object nothing allowed ' . $class] = [['name' => 'foo'], $class, []];
}
$cases['object with all arguments'] = [['name' => 'foo', 'color' => 'blue'], Own\MandatoryArgument::class];
$cases['object from string'] = ['foo', Own\PublicName::class];
$cases['animal'] = [['name' => 'John Doe'], Animals\Animal::class];
$cases['animal from string'] = ['fluffy', Animals\Animal::class];
$cases['cat from string'] = ['tigger', Animals\Cat::class];
$cases['dog from string finds the converter of the parent'] = ['fluffy', Animals\Dog::class];
$cases['countable'] = [1, Animals\Countable::class];
$cases['competing converters of interfaces'] = [1, Own\ExtendedCountable::class];
$cases['cat with types'] = [['color' => 'black', 'height' => '30', 'numberOfEars' => 2], Animals\Cat::class];
$cases['cat with wrong number'] = [['color' => 'black', 'height' => 'tall', 'numberOfEars' => 'many'], Animals\Cat::class];
$cases['cat skipping a property'] = [['color' => 'black'], Animals\Cat::class, [['skipProperties', '', 'color']]];
$cases['cat with all but one property'] = [['color' => 'black'], Animals\Cat::class, [['allowAllPropertiesExcept', '', 'color']]];
$cases['cat with all but one property, skipping'] = [['color' => 'black', 'height' => '3'], Animals\Cat::class, [['allowAllPropertiesExcept', '', 'color'], ['skipUnknownProperties', '']]];
$cases['cat denied wins over allowed'] = [['color' => 'black'], Animals\Cat::class, [['allowAllPropertiesExcept', '', 'color'], $allow('', 'color')]];
$cases['cat unknown properties'] = [['color' => 'black', 'height' => '3'], Animals\Cat::class, [$allow('', 'color')]];
$cases['cat unknown properties skipped'] = [['color' => 'black', 'height' => '3'], Animals\Cat::class, [$allow('', 'color'), ['skipUnknownProperties', '']]];
$cases['cat mapping'] = [['colour' => 'black'], Animals\Cat::class, [$allow('', 'color'), ['setMapping', '', 'colour', 'color']]];
$cases['cat mapping of the denied name'] = [['colour' => 'black'], Animals\Cat::class, [$allow('', 'colour'), ['setMapping', '', 'colour', 'color']]];
$cases['cat placeholder allows every property'] = [['color' => 'black'], Animals\Cat::class, [['allowProperties', '*', 'x']]];
$cases['type'] = [['name' => 'John Doe', '__type' => Animals\Cat::class], Animals\Animal::class, [...$all, $override]];
$cases['type not allowed'] = [['name' => 'John Doe', '__type' => Animals\Cat::class], Animals\Animal::class, $all];
$cases['type not allowed by default'] = [['__type' => Animals\Animal::class], Own\Nothing::class];
$cases['type allowed by 1'] = [['__type' => Animals\Cat::class], Animals\Animal::class, [...$all, ['option', '', ObjectConverter::class, ObjectConverter::CONFIGURATION_OVERRIDE_TARGET_TYPE_ALLOWED, 1]]];
$cases['type is the same'] = [['name' => 'x', '__type' => Animals\Animal::class], Animals\Animal::class, [...$all, $override]];
$cases['type is no subtype'] = [['__type' => Animals\Animal::class], Own\Nothing::class, [...$all, $override]];
$cases['type is a parent'] = [['__type' => Animals\Animal::class], Animals\Cat::class, [...$all, $override]];
$cases['type does not exist'] = [['__type' => 'No\\Such\\Thing'], Animals\Animal::class, [...$all, $override]];
$cases['type of an entity'] = [['__type' => Own\SpecialAccount::class, 'extra' => 'x'], Own\Account::class, [...$all, $override, $create()]];
$cases['type of an entity not allowed'] = [['__type' => Own\SpecialAccount::class, 'extra' => 'x'], Own\Account::class];
$animals = [['name' => 'Zebra'], ['name' => 'Lion']];
$cases['collection'] = [['collection' => $animals], Animals\Animals::class, [...$all, ['allowAllProperties', 'collection.*']]];
$cases['collection, elements not allowed'] = [['collection' => $animals], Animals\Animals::class, [...$all]];
$cases['collection, properties of elements not allowed'] = [['collection' => $animals], Animals\Animals::class, [...$all, ['allowAllProperties', 'collection']]];
$cases['collection, one element allowed'] = [['collection' => $animals], Animals\Animals::class, [...$all, $allow('collection', '0'), $allow('collection.0', 'name')]];
$cases['cats and horses'] = [['cats' => [['color' => 'black']]], Animals\Home::class, [$allow('', 'cats'), $allow('cats.*', 'color')]];
$cases['horses'] = [['horses' => [['color' => 'black'], ['color' => 'white']]], Animals\Home::class, [$allow('', 'horses'), $allow('horses.*', 'color'), $create('horses.*')]];
$cases['horses, one empty'] = [['horses' => [['color' => 'black'], '']], Animals\Home::class, [$allow('', 'horses'), $allow('horses.*', 'color'), $create('horses.*')]];
$cases['horses, creation not allowed'] = [['horses' => [['color' => 'black']]], Animals\Home::class, [$allow('', 'horses'), $allow('horses.*', 'color')]];
$cases['horses, no array'] = [['horses' => 'x'], Animals\Home::class];
$storage = ObjectStorage::class . '<' . Animals\Cat::class . '>';
$cases['storage of cats'] = [[['color' => 'black'], ['color' => 'white']], $storage, [...$all, ['allowAllProperties', '*']]];
$cases['storage of cats from string'] = ['foo', $storage, [['allowAllProperties', 'foo']]];
$cases['storage without element type'] = [['a'], ObjectStorage::class];
$cases['storage without element type, empty'] = [[], ObjectStorage::class];
$cases['storage of cats, integer'] = [5, $storage];

// Persistent objects; 1, 2 and 3 exist
$account = Own\Account::class;
foreach ([0, '0', '', 1, '1', '01', '1_5', '1_', '_1', '9', 9, 'foo', '1 OR 1=1', '-1', '1.5', ' 1', null, [], ['__identity' => 1], ['__identity' => '2'], ['__identity' => '9'], ['__identity' => ''], ['__identity' => '0'], ['__identity' => null], ['__identity' => 'foo'], ['__identity' => ['1']], ['__identity' => '1_7']] as $source) {
    $cases['account ' . json_encode($source)] = [$source, $account];
    $cases['account, nothing allowed, ' . json_encode($source)] = [$source, $account, []];
}
$cases['account created'] = [['name' => 'x'], $account];
$cases['account changed'] = [['__identity' => '1', 'name' => 'x'], $account];
$cases['account changed, not allowed'] = [['__identity' => '1', 'name' => 'x'], $account, $all];
$cases['account changed, only creation allowed'] = [['__identity' => '1', 'name' => 'x'], $account, [...$all, $create()]];
$cases['account changed, allowed'] = [['__identity' => '1', 'name' => 'x'], $account, [$allow('', 'name'), $modify()]];
$cases['account changed, allowed by 1'] = [['__identity' => '1', 'name' => 'x'], $account, [$allow('', 'name'), ['option', '', PersistentObjectConverter::class, PersistentObjectConverter::CONFIGURATION_MODIFICATION_ALLOWED, 1]]];
$cases['account changed, property not allowed'] = [['__identity' => '1', 'level' => '9'], $account, [$allow('', 'name'), $modify()]];
$cases['account changed, property not allowed but skipped'] = [['__identity' => '1', 'level' => '9', 'name' => 'x'], $account, [$allow('', 'name'), $modify(), ['skipUnknownProperties', '']]];
$cases['account missing and changed, not allowed'] = [['__identity' => '9', 'name' => 'x'], $account, $all];
$cases['account created, not allowed'] = [['name' => 'x'], $account, $all];
$cases['account created, only modification allowed'] = [['name' => 'x'], $account, [...$all, $modify()]];
$cases['account created, allowed'] = [['name' => 'x'], $account, [$allow('', 'name'), $create()]];
$cases['account created, allowed by "1"'] = [['name' => 'x'], $account, [$allow('', 'name'), ['option', '', PersistentObjectConverter::class, PersistentObjectConverter::CONFIGURATION_CREATION_ALLOWED, '1']]];
$cases['account options of the parent converter are none of the child'] = [['name' => 'x'], $account, [$allow('', 'name'), ['option', '', ObjectConverter::class, PersistentObjectConverter::CONFIGURATION_CREATION_ALLOWED, true]]];
$cases['account override option set for the child converter'] = [['__type' => Own\SpecialAccount::class], $account, [$create(), ['option', '', PersistentObjectConverter::class, ObjectConverter::CONFIGURATION_OVERRIDE_TARGET_TYPE_ALLOWED, true]]];
$cases['account options replaced'] = [['name' => 'x'], $account, [$allow('', 'name'), $create(), ['options', '', PersistentObjectConverter::class, []]]];
foreach ([
    'uid' => 7, 'pid' => 5, '_localizedUid' => 3, '_languageUid' => 3, '_isClone' => true, '_cleanProperties' => [], 'admin' => '1', 'secret' => 'x', 'unknown' => 'x', 'label' => 'x',
    'age' => '44', 'level' => '3', 'ratio' => '1.5', 'active' => '1', 'note' => 'x', 'count' => '7', 'options' => ['a' => ['b']], 'born' => '2020-01-02T03:04:05+00:00', 'seen' => '2020-01-02T03:04:05+00:00',
    'parent' => '2', 'grade' => 'high', 'first_name' => 'Jane', 'firstName' => 'Jane', 'lateText' => 'x', 'untyped' => 'x', 'either' => '5', 'parent.name' => 'x', 'parent[name]' => 'x', 'Name' => 'x', '' => 'x', 0 => 'x',
    'code' => ['code' => 'c'], 'codes' => [['code' => 'a'], ['code' => 'b']], 'children' => ['2', '3'], '__identity' => null, '__type' => null,
] as $property => $value) {
    $cases['account property ' . $property] = [[$property => $value], $account];
}
foreach (['age', 'level', 'ratio', 'active', 'note', 'options', 'born', 'parent', 'grade', 'name', 'lateText', 'codes'] as $property) {
    $cases['account empty ' . $property] = [[$property => ''], $account];
}
foreach (['age' => 'x', 'level' => 'x', 'ratio' => 'x', 'grade' => 'x', 'parent' => '9', 'born' => 'x', 'name' => ['x']] as $property => $value) {
    $cases['account wrong ' . $property] = [[$property => $value, 'note' => 'kept'], $account];
}
$cases['account integer for a string'] = [['name' => 5], $account, [...$all, $create(), ['option', 'name', PersistentObjectConverter::class, ObjectConverter::CONFIGURATION_TARGET_TYPE, 'integer']]];
$cases['account wrong text for an integer'] = [['level' => 'x'], $account, [...$all, $create(), ['option', 'level', PersistentObjectConverter::class, ObjectConverter::CONFIGURATION_TARGET_TYPE, 'string']]];
$cases['account nested change by default'] = [['parent' => ['__identity' => '2', 'name' => 'x']], $account];
$cases['account nested change'] = [['parent' => ['__identity' => '2', 'name' => 'x']], $account, [$allow('', 'parent'), $create(), $allow('parent', 'name'), $modify('parent')]];
$cases['account nested change, parent not allowed'] = [['parent' => ['__identity' => '2', 'name' => 'x']], $account, [$create(), $allow('parent', 'name'), $modify('parent')]];
$cases['account nested change, name not allowed'] = [['parent' => ['__identity' => '2', 'name' => 'x']], $account, [$allow('', 'parent'), $create(), $modify('parent')]];
$cases['account nested change, not allowed'] = [['parent' => ['__identity' => '2', 'name' => 'x']], $account, [$allow('', 'parent'), $create(), $allow('parent', 'name')]];
$cases['account nested wrong value'] = [['parent' => ['age' => 'x', 'parent' => ['level' => 'y']]], $account, [...$all, $create(), ...array_map(static fn(string $path) => ['allowAllProperties', $path], ['parent', 'parent.parent']), $create('parent'), $create('parent.parent')]];
$cases['account nested missing'] = [['parent' => ['parent' => '9']], $account, [...$all, $create(), ['allowAllProperties', 'parent'], $create('parent')]];
$cases['account children replaced'] = [['__identity' => '1', 'children' => ['3', ['__identity' => '2']]], $account];
$cases['account children removed'] = [['__identity' => '1', 'children' => ''], $account];
$cases['account children created'] = [['children' => [['name' => 'a'], ['name' => 'b']]], $account, [...$all, $create(), ['allowAllProperties', 'children.*'], $create('children.*')]];
$cases['placeholder copied to the property'] = [['children' => [['name' => 'a', 'note' => 'n']]], $account, [...$all, $create(), $allow('children.*', 'name'), $create('children.*'), $allow('children.0', 'note')]];
$cases['value object'] = [['code' => 'c'], Own\Code::class];
$cases['value object with identity'] = [['__identity' => '1', 'code' => 'c'], Own\Code::class];
$cases['value object with identity, creation not allowed'] = [['__identity' => '1', 'code' => 'c'], Own\Code::class, [...$all, $modify()]];
$cases['value object without argument'] = [[], Own\Code::class];
$cases['value object missing argument'] = [['uid' => 1], Own\Code::class];
$cases['XCLASS'] = [['name' => 'x'], Own\ReplacedAccount::class];
$cases['XCLASS as type'] = [['__type' => Own\ReplacedAccount::class], Own\ReplacedAccount::class, [...$all, $override, $create()]];
foreach (['1:/user_upload/file.txt', '1', 1, 'file:1', '1:/user_upload/', '1:/missing.txt', 'nothing', '99', ['x']] as $source) {
    $cases['file ' . json_encode($source)] = [$source, TYPO3\CMS\Extbase\Domain\Model\File::class];
}
foreach ([1, 99, '1', 0] as $source) {
    $cases['file reference ' . json_encode($source)] = [$source, TYPO3\CMS\Extbase\Domain\Model\FileReference::class];
}
foreach (['1:/user_upload/', '1:/missing/', '1:/user_upload/file.txt', 1] as $source) {
    $cases['folder ' . json_encode($source)] = [$source, TYPO3\CMS\Extbase\Domain\Model\Folder::class];
}

return $cases;
