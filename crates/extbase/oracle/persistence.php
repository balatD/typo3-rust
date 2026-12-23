<?php

/*
 * Scenarios of PersistenceOracleTest.php: the upstream functional tests of
 * sysext/extbase/Tests/Functional/Persistence as steps [operation, ...], see step() there, and
 * more steps on the same data. "data" names the CSV files below Tests/Functional/Persistence,
 * "tca" lists changes as [path, value].
 */

use TYPO3\CMS\Core\Context\LanguageAspect;
use TYPO3\CMS\Extbase\Domain\Model\Category as ExtbaseCategory;
use TYPO3\CMS\Extbase\Domain\Model\File;
use TYPO3\CMS\Extbase\Domain\Model\FileReference;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;
use TYPO3\CMS\Extbase\Tests\Functional\Persistence\Generic\Mapper\Fixtures\HydrationFixtureEntity;
use TYPO3Tests\BlogExample\Domain\Model\Administrator;
use TYPO3Tests\BlogExample\Domain\Model\Blog;
use TYPO3Tests\BlogExample\Domain\Model\Category;
use TYPO3Tests\BlogExample\Domain\Model\Comment;
use TYPO3Tests\BlogExample\Domain\Model\CustomDate;
use TYPO3Tests\BlogExample\Domain\Model\DateExample;
use TYPO3Tests\BlogExample\Domain\Model\DateTimeImmutableExample;
use TYPO3Tests\BlogExample\Domain\Model\Enum\AgeGroup;
use TYPO3Tests\BlogExample\Domain\Model\Enum\Salutation;
use TYPO3Tests\BlogExample\Domain\Model\FrontendUserGroup;
use TYPO3Tests\BlogExample\Domain\Model\Info;
use TYPO3Tests\BlogExample\Domain\Model\NoTcaEntity;
use TYPO3Tests\BlogExample\Domain\Model\Person;
use TYPO3Tests\BlogExample\Domain\Model\Post;
use TYPO3Tests\BlogExample\Domain\Model\RegistryEntry;
use TYPO3Tests\BlogExample\Domain\Model\RestrictedComment;
use TYPO3Tests\BlogExample\Domain\Model\Tag;
use TYPO3Tests\BlogExample\Domain\Model\TtContent;
use TYPO3Tests\BlogExample\Domain\Model\TtContentWithCType;
use TYPO3Tests\BlogExample\Domain\Model\UntypedPropertyExample;
use TYPO3Tests\BlogExample\Domain\Repository\AdministratorRepository;
use TYPO3Tests\BlogExample\Domain\Repository\BlogRepository;
use TYPO3Tests\BlogExample\Domain\Repository\CategoryRepository;
use TYPO3Tests\BlogExample\Domain\Repository\DateExampleRepository;
use TYPO3Tests\BlogExample\Domain\Repository\DateTimeImmutableExampleRepository;
use TYPO3Tests\BlogExample\Domain\Repository\PersonRepository;
use TYPO3Tests\BlogExample\Domain\Repository\PostRepository;
use TYPO3Tests\BlogExample\Domain\Repository\RegistryEntryRepository;
use TYPO3Tests\BlogExample\Domain\Repository\RestrictedCommentRepository;
use TYPO3Tests\BlogExample\Domain\Repository\TtContentRepository;
use TYPO3Tests\ParentChildTranslation\Domain\Repository\MainRepository;
use TYPO3Tests\TestDataMapper\Domain\Model\ConstructorPromotionExample;
use TYPO3Tests\TestDataMapper\Domain\Model\CustomDateTime;
use TYPO3Tests\TestDataMapper\Domain\Model\Enum\IntegerBackedEnum;
use TYPO3Tests\TestDataMapper\Domain\Model\Enum\StringBackedEnum;
use TYPO3Tests\TestDataMapper\Domain\Model\Example as DataMapperExample;
use TYPO3Tests\TestJsonFields\Domain\Model\Example as JsonExample;
use TYPO3Tests\TestJsonFields\Domain\Repository\ExampleRepository;
use TYPO3Tests\TestJsonFields\Domain\Type\JsonValue;
use TYPO3Tests\TestStartingpoint\Domain\Repository\DummyRepository;

$ref = static fn(string $name): array => ['ref' => $name];
$enum = static fn(\UnitEnum $case): array => ['enum' => $case::class . '::' . $case->name];
$date = static fn(string $time, string $class = \DateTime::class): array => ['date' => $time, 'class' => $class];
$json = static fn(string $value): array => ['value' => $value, 'class' => JsonValue::class];

const FREE = LanguageAspect::OVERLAYS_OFF;
const MIXED = LanguageAspect::OVERLAYS_MIXED;
const ON = LanguageAspect::OVERLAYS_ON;
const FLOATING = LanguageAspect::OVERLAYS_ON_WITH_FLOATING;

const POST = 'tx_blogexample_domain_model_post';
const BLOG = 'tx_blogexample_domain_model_blog';
const TIME = 1700000000;

$scenarios = [];
$both = static function (string $name, array $scenario) use (&$scenarios): void {
    foreach (['frontend', 'backend'] as $application) {
        $scenarios[$name . ' (' . $application . ')'] = ['application' => $application] + $scenario;
    }
};
$backend = static function (string $name, array $scenario) use (&$scenarios): void {
    $scenarios[$name] = ['application' => 'backend'] + $scenario;
};
$post = static fn(string $name, string $title): array => [
    ['new', $name, Post::class],
    ['call', $name, 'setDate', [['date' => '@' . TIME, 'class' => \DateTime::class]]],
    ['call', $name, 'setTitle', [$title]],
];
/** Every object of a storage as variable of its own: $prefix0, $prefix1, ... */
$items = static fn(string $prefix, string $storage, int $count): array => array_map(
    static fn(int $i): array => ['item', $prefix . $i, $storage, $i],
    range(0, $count - 1)
);

// RelationTest

$relation = ['data' => ['Fixtures/RelationTestImport.csv']];
$blog = [['find', 'blog', BlogRepository::class, 1]];
$persistBlog = [['update', 'blog', BlogRepository::class], ['persist'], ['dump', 'blog', 2]];
$posts = [...$blog, ['call', 'blog', 'getPosts', [], 'storage'], ['clone', 'posts', 'storage'], ...$items('p', 'posts', 10)];
$new = [
    ...$post('new', 'INSERTED POST at position 6'),
    ['call', 'new', 'setBlog', [$ref('blog')]],
    ['call', 'new', 'setContent', ['Bla Bla Bla']],
];
$addPosts = static fn(string ...$names): array => array_map(
    static fn(string $name): array => ['call', 'blog', 'addPost', [$ref($name)]],
    $names
);
$both('attachPostToBlogAtTheEnd', $relation + ['steps' => [...$blog, ...$new, ...$addPosts('new'), ...$persistBlog, ['persist']]]);
$backend('removeLastPostFromBlog', $relation + ['steps' => [...$posts, ['call', 'blog', 'removePost', [$ref('p9')]], ...$persistBlog]]);
$backend('addPostToBlogInTheMiddle', $relation + ['steps' => [
    ...$posts,
    ['call', 'storage', 'removeAll', [$ref('posts')]],
    ...$new,
    ...$addPosts('p0', 'p1', 'p2', 'p3', 'p4', 'new', 'p5', 'p6', 'p7', 'p8', 'p9'),
    ...$persistBlog,
]]);
$backend('removeMiddlePostFromBlog', $relation + ['steps' => [...$posts, ['call', 'blog', 'removePost', [$ref('p4')]], ...$persistBlog]]);
$backend('movePostFromEndToTheMiddle', $relation + ['steps' => [
    ...$posts,
    ['call', 'storage', 'removeAll', [$ref('posts')]],
    ['call', 'p9', 'setTitle', ['MOVED POST']],
    ...$addPosts('p0', 'p1', 'p2', 'p3', 'p4', 'p9', 'p5', 'p6', 'p7', 'p8'),
    ...$persistBlog,
]]);
$backend('swap posts and add another one', $relation + ['steps' => [
    ...$posts,
    ['call', 'blog', 'removePost', [$ref('p1')]],
    ['call', 'blog', 'addPost', [$ref('p1')]],
    ...$new,
    ...$addPosts('new'),
    ['call', 'blog', 'removePost', [$ref('p5')]],
    ...$persistBlog,
    ['call', 'p1', 'setTitle', ['Changed through the blog']],
    ...$persistBlog,
]]);

$tagged = [
    ['find', 'post', PostRepository::class, 1],
    ['call', 'post', 'getTags', [], 'tags'],
    ...$items('t', 'tags', 10),
];
$persistPost = [['update', 'post', PostRepository::class], ['persist'], ['dump', 'post', 2]];
$addTags = static fn(string ...$names): array => array_map(
    static fn(string $name): array => ['call', 'post', 'addTag', [$ref($name)]],
    $names
);
$emptyTags = [['new', 'empty', ObjectStorage::class], ['call', 'post', 'setTags', [$ref('empty')]]];
$both('attachTagToPostAtTheEnd', $relation + ['steps' => [...$tagged, ['new', 'tag', Tag::class, ['sdufhisdhuf']], ...$addTags('tag'), ...$persistPost]]);
$backend('removeLastTagFromPost', $relation + ['steps' => [...$tagged, ['call', 'post', 'removeTag', [$ref('t9')]], ...$persistPost]]);
$backend('addTagToPostInTheMiddle', $relation + ['steps' => [
    ...$tagged,
    ...$emptyTags,
    ['new', 'tag', Tag::class, ['INSERTED TAG at position 6 : ']],
    ...$addTags('t0', 't1', 't2', 't3', 't4', 'tag', 't5', 't6', 't7', 't8', 't9'),
    ...$persistPost,
]]);
$backend('removeMiddleTagFromPost', $relation + ['steps' => [...$tagged, ['call', 'post', 'removeTag', [$ref('t4')]], ...$persistPost]]);
$backend('moveTagFromEndToTheMiddle', $relation + ['steps' => [
    ...$tagged,
    ['call', 'post', 'removeTag', [$ref('t9')]],
    ...$emptyTags,
    ...$addTags('t0', 't1', 't2', 't3', 't4', 't9', 't5', 't6', 't7', 't8', 't9'),
    ...$persistPost,
]]);
$backend('move a tag within its storage', $relation + ['steps' => [
    ...$tagged,
    ['call', 'post', 'removeTag', [$ref('t2')]],
    ...$addTags('t2'),
    ...$persistPost,
]]);
$backend('remove all tags', $relation + ['steps' => [...$tagged, ['call', 'post', 'removeAllTags'], ...$persistPost]]);
$both('mm relations with match fields', $relation + ['steps' => [
    ['find', 'post', PostRepository::class, 1],
    ['call', 'post', 'getCategories'],
    ...array_map(static fn(int $uid): array => ['query', PostRepository::class, ['matching' => ['contains', 'categories', $uid]]], [1, 4, 5]),
    ['new', 'category', Category::class],
    ['call', 'category', 'setTitle', ['New Category']],
    ['call', 'post', 'addCategory', [$ref('category')]],
    ...$persistPost,
]]);
$both('adjustingMmRelationWithTablesnameAndFieldnameFieldDoNotTouchOtherRelations', $relation + ['steps' => [
    ['find', 'post', PostRepository::class, 1],
    ['call', 'post', 'getCategories', [], 'categories'],
    ['item', 'category', 'categories', 0],
    ['call', 'post', 'removeCategory', [$ref('category')]],
    ['call', 'post', 'addCategory', [$ref('category')]],
    ...$persistPost,
    ['find', 'blog', BlogRepository::class, 1],
    ['dump', 'blog', 2],
]]);
$requests = [
    [],
    ['offset' => 0],
    ['limit' => 100],
    ['offset' => 0, 'limit' => 100],
    ['orderings' => []],
    ['orderings' => [['uid', 'ASC']], 'offset' => 1, 'limit' => 100],
    ['orderings' => [['uid', 'DESC']], 'limit' => 2],
    ['orderings' => [['uid', 'ASC']], 'offset' => 1],
];
$distinct = [
    'distinct posts by publisher' => [PostRepository::class, ['or', ['equals', 'author.uid', 1], ['equals', 'reviewer.uid', 1]]],
    'distinct blogs by posts since' => [BlogRepository::class, ['greaterThanOrEqual', 'posts.date', $date('2017-08-01')]],
    'distinct persons by tag name' => [PersonRepository::class, ['or', ['equals', 'tags.name', 'SharedTag'], ['equals', 'tagsSpecial.name', 'SharedTag']]],
    'distinct posts by author tag name' => [PostRepository::class, ['or', ['equals', 'author.tags.name', 'SharedTag'], ['equals', 'author.tagsSpecial.name', 'SharedTag']]],
];
foreach ($distinct as $name => [$repository, $constraint]) {
    $both($name, $relation + ['steps' => array_map(
        static fn(array $request): array => ['query', $repository, ['matching' => $constraint] + $request],
        $requests
    )]);
}

// AddTest, UpdateTest, history

$history = ['features' => ['extbase.enableHistoryTracking' => true], 'data' => []];
$newBlog = static fn(string $title): array => [['new', 'blog', Blog::class], ['call', 'blog', 'setTitle', [$title]]];
$addBlog = [['add', 'blog', BlogRepository::class], ['persist']];
$both('addObjectSetsDefaultLanguageTest', $history + ['steps' => [...$newBlog('aDi1oogh'), ...$addBlog, ['dump', 'blog', 1], ['identifier', 'blog'], ['isNew', 'blog']]]);
$backend('addObjectSetsDefinedLanguageTest', $history + ['steps' => [...$newBlog('aDi1oogh'), ['call', 'blog', '_setProperty', ['_languageUid', -1]], ...$addBlog, ['dump', 'blog', 1]]]);
$backend('addObjectPersistsEnumProperty', $history + ['steps' => [
    ['new', 'person', Person::class],
    ['call', 'person', 'setSalutation', [$enum(Salutation::MR)]],
    ['add', 'person'],
    ['persist'],
    ['byIdentifier', 'same', Person::class, 1],
    ['clear'],
    ['byIdentifier', 'other', Person::class, 1],
    ['dump', 'other', 1],
]]);
$both('addObjectSetsPidFromParentObject', $history + ['steps' => [
    ...$post('post', 'My Post'),
    ['new', 'administrator', Administrator::class],
    ['call', 'administrator', 'setName', ['Admin']],
    ...$newBlog('My Blog'),
    ['call', 'blog', 'setPid', [123]],
    ['call', 'blog', 'addPost', [$ref('post')]],
    ['call', 'blog', 'setAdministrator', [$ref('administrator')]],
    ...$addBlog,
    ['dump', 'blog', 2],
]]);
$plugin = ['extensionName' => 'blog_example', 'pluginName' => 'test'];
$backend('addObjectRespectsPersistenceStoragePid', $history + ['configuration' => ['persistence' => ['storagePid' => 10]] + $plugin, 'steps' => [...$newBlog('My Blog'), ...$addBlog, ['find', 'found', BlogRepository::class, 1], ['query', BlogRepository::class, []]]]);
$backend('addObjectUsesTheFirstStoragePage', $history + ['configuration' => ['persistence' => ['storagePid' => '12, 11']] + $plugin, 'steps' => [...$newBlog('My Blog'), ...$addBlog, ['query', BlogRepository::class, []]]]);
$backend('addObjectRespectsNewRecordStoragePid', $history + [
    'configuration' => ['persistence' => ['classes' => [Blog::class => ['newRecordStoragePid' => 20], Post::class => ['newRecordStoragePid' => 30]]]] + $plugin,
    'steps' => [...$post('post', 'My Post'), ...$newBlog('My Blog'), ['call', 'blog', 'addPost', [$ref('post')]], ...$addBlog],
]);
$backend('addObjectDoesNotWriteHistoryEntryWhenFeatureFlagDisabled', ['data' => [], 'steps' => [...$newBlog('A test blog'), ...$addBlog]]);
$rename = [['call', 'blog', 'setTitle', ['A renamed test blog']], ['update', 'blog', BlogRepository::class], ['persist']];
$both('historyEntriesOfPersistenceRuns', $history + ['steps' => [
    ...$newBlog('A test blog'),
    ['call', 'blog', 'setDraftNote', ['Not stored']],
    ['call', 'blog', 'setEditToken', ['Not stored either']],
    ...$addBlog,
    ...$rename,
    ['find', 'found', BlogRepository::class, 1],
    ['remove', 'found', BlogRepository::class],
    ['persist'],
    ['isNew', 'blog'],
    ['find', 'found', BlogRepository::class, 1],
]]);
$scenarios['history of a frontend user'] = ['application' => 'frontend', 'user' => ['frontend', 7]] + $history + ['steps' => [...$newBlog('A test blog'), ...$addBlog, ...$rename]];
$scenarios['history of a backend user'] = ['application' => 'backend', 'user' => ['backend', 3]] + $history + ['steps' => [...$newBlog('A test blog'), ...$addBlog, ['remove', 'blog'], ['persist']]];
$backend('noHistoryWhenTrackingIsDisabled', $history + ['steps' => [
    ['new', 'person', Person::class, ['Firstname', 'Lastname', 'test@example.com']],
    ['add', 'person', PersonRepository::class],
    ['persist'],
    ['call', 'person', 'setFirstname', ['UpdatedFirstname']],
    ['update', 'person', PersonRepository::class],
    ['persist'],
    ['remove', 'person', PersonRepository::class],
    ['persist'],
]]);
$backend('addObjectWithoutTca', $history + ['steps' => [['new', 'entity', NoTcaEntity::class], ['call', 'entity', 'setTitle', ['Test']], ['add', 'entity'], ['persist']]]);
$backend('history of relations and dates', $history + ['steps' => [
    ['new', 'info', Info::class],
    ['call', 'info', 'setName', ['ShouldNotAppearInHistory']],
    ['add', 'info'],
    ['persist'],
    ...$post('post', 'Test Post'),
    ['call', 'post', 'setAdditionalName', [$ref('info')]],
    ['add', 'post', PostRepository::class],
    ['persist'],
    ['dump', 'post', 2],
    ['new', 'registry', RegistryEntry::class],
    ['call', 'registry', 'setName', ['x']],
    ['add', 'registry'],
    ['persist'],
]]);
$jsonExample = [
    ['new', 'example', JsonExample::class],
    ['call', 'example', 'setTitle', ['test 1']],
    ['call', 'example', 'setNativeJsonAsTextField', ['{"nativeJsonAsTextField":123}']],
    ['call', 'example', 'setTcaJsonField', ['{"tcaJsonField":987}']],
];
$both('objectWithJsonAsStringsCanBePersisted', $history + ['steps' => [
    ...$jsonExample,
    ['add', 'example', ExampleRepository::class],
    ['persist'],
    ['call', 'example', 'setTitle', ['test 1 updated']],
    ['call', 'example', 'setNativeJsonAsTextField', ['{"nativeJsonAsTextField":234}']],
    ['call', 'example', 'setTcaJsonField', ['{"tcaJsonField":876}']],
    ['update', 'example', ExampleRepository::class],
    ['persist'],
    ['clear'],
    ['find', 'example', ExampleRepository::class, 1],
    ['dump', 'example', 1],
]]);
$both('coreTypes', ['data' => [], 'steps' => [
    ...$jsonExample,
    ['add', 'example'],
    ['persist'],
    ['call', 'example', 'setTypedJsonField', [$json('{"foo":"bar"}')]],
    ['call', 'example', 'setNullableTypedJsonField', [$json('{"nullable":true,"values":[1,2]}')]],
    ['update', 'example'],
    ['persist'],
    ['clear'],
    ['find', 'example', ExampleRepository::class, 1],
    ['dump', 'example', 1],
    ['call', 'example', '_isDirty'],
    ['call', 'example', 'setNullableTypedJsonField', [null]],
    ['update', 'example'],
    ['persist'],
    ['clear'],
    ['find', 'example', ExampleRepository::class, 1],
    ['dump', 'example', 1],
]]);
$both('nullable relations and dates set to null', ['data' => [], 'steps' => [
    ['new', 'person', Person::class, ['Firstname', 'Lastname', 'email@domain.tld']],
    ...$post('post', 'A blogpost'),
    ['call', 'post', 'setContent', ['Content of the blogpost']],
    ['call', 'post', 'setAuthor', [$ref('person')]],
    ['call', 'post', 'setArchiveDate', [$date('@1600000000')]],
    ['add', 'post', PostRepository::class],
    ['persist'],
    ['find', 'post', PostRepository::class, 1],
    ['call', 'post', 'setAuthor', [null]],
    ['call', 'post', 'setArchiveDate', [null]],
    ['update', 'post', PostRepository::class],
    ['persist'],
    ['clear'],
    ['find', 'post', PostRepository::class, 1],
    ['dump', 'post', 1],
]]);
$backend('updateObjectSetsNullAsNullForSimpleTypes', ['data' => [], 'steps' => [
    ...$newBlog('aDi1oogh'),
    ['call', 'blog', 'setSubtitle', ['subtitle']],
    ...$addBlog,
    ['call', 'blog', 'setSubtitle', [null]],
    ['update', 'blog', BlogRepository::class],
    ['persist'],
]]);

// NonDomainObjectPropertyPersistenceTest

$backend('enums and nullable scalars', ['data' => [], 'steps' => [
    ['new', 'one', Person::class, ['John', 'Doe', 'john@example.com']],
    ['add', 'one'],
    ['new', 'two', Person::class, ['Baby', 'Doe', 'john@example.com']],
    ['call', 'two', 'setAgeGroup', [$enum(AgeGroup::Baby)]],
    ['call', 'two', 'setAge', [0]],
    ['add', 'two'],
    ['new', 'three', Person::class, ['Sr. John', 'Doe', 'john@example.com']],
    ['call', 'three', 'setAgeGroup', [$enum(AgeGroup::Senior)]],
    ['call', 'three', 'setAge', [80]],
    ['add', 'three'],
    ['persist'],
    ['clear'],
    ...array_map(static fn(int $uid): array => ['find', 'p' . $uid, PersonRepository::class, $uid], [1, 2, 3]),
    ...array_map(static fn(int $uid): array => ['dump', 'p' . $uid, 1], [1, 2, 3]),
    ['call', 'p3', 'setAgeGroup', [null]],
    ['call', 'p3', 'setAge', [null]],
    ['update', 'p3'],
    ['persist'],
]]);

// Dates: DataMapperTest, BackendTest, QueryParserTest

foreach ([true, false] as $consistent) {
    $dates = ['features' => ['extbase.consistentDateTimeHandling' => $consistent], 'data' => []];
    $suffix = $consistent ? ' (consistent)' : ' (legacy)';
    $steps = [];
    foreach (['DatetimeInt', 'DatetimeText', 'DatetimeDatetime'] as $property) {
        foreach (['2016-03-06T12:40:00+01:00', '2025-01-21T15:10:03Z', '2025-01-21T15:10:03+03:00', '@0'] as $time) {
            $steps = [
                ...$steps,
                ['new', 'example', DateExample::class],
                ['call', 'example', 'set' . $property, [$date($time)]],
                ['add', 'example'],
                ['persist'],
                ['identifier', 'example', 'uid'],
                ['clear'],
                ['byIdentifier', 'example', DateExample::class, $ref('uid')],
                ['dump', 'example', 1],
                ['call', 'example', '_isDirty'],
                ['call', 'example', '_setProperty', [lcfirst($property), null]],
                ['update', 'example'],
                ['persist'],
            ];
        }
    }
    $backend('dates' . $suffix, $dates + ['steps' => $steps]);
    $steps = [];
    foreach (['Int', 'Text', 'Datetime'] as $property) {
        $steps = [
            ...$steps,
            ['new', 'example', DateTimeImmutableExample::class],
            ['call', 'example', 'setDatetimeImmutable' . $property, [$date('2018-07-24T20:40:00', \DateTimeImmutable::class)]],
            ['add', 'example'],
            ['persist'],
            ['identifier', 'example', 'uid'],
            ['clear'],
            ['byIdentifier', 'example', DateTimeImmutableExample::class, $ref('uid')],
            ['dump', 'example', 1],
        ];
    }
    $backend('immutable dates' . $suffix, $dates + ['steps' => $steps]);
    $backend('custom dates' . $suffix, $dates + ['steps' => [
        ['new', 'example', DateExample::class],
        ['call', 'example', 'setCustomDate', [$date('2016-03-06T00:00:00+01:00', CustomDate::class)]],
        ['add', 'example'],
        ['persist'],
        ['clear'],
        ['byIdentifier', 'example', DateExample::class, 1],
        ['dump', 'example', 1],
        ['call', 'example', '_isDirty'],
        ['map', 'mapped', DataMapperExample::class, [['uid' => 123, 'custom_date_time' => '2013-01-01 01:02:03']]],
        ['dump', 'mapped', 1],
    ]]);
    $rows = [
        'nothing' => [null, null],
        'timestamp' => [1, null],
        'empty timestamp' => [0, null],
        'invalid date' => ['0000-00-00', 'date'],
        'valid date' => ['2013-01-01', 'date'],
        'invalid datetime' => ['0000-00-00 00:00:00', 'datetime'],
        'valid datetime' => ['2013-01-01 01:02:03', 'datetime'],
        'null datetime' => [null, 'datetime'],
        'null time' => [null, 'time'],
    ] + ($consistent ? [
        // Without the feature the time is one of today.
        'invalid time' => ['00:00:00', 'time'],
        'valid time' => ['01:02:03', 'time'],
    ] : ['invalid time' => ['00:00:00', 'time']]);
    $steps = [];
    foreach ($rows as [$value, $format]) {
        $row = [['uid' => 123, 'initialized_date_time_property' . ($format !== null ? '_' . $format : '') => $value]];
        $steps[] = ['map', 'example', DataMapperExample::class, $row];
        $steps[] = ['dump', 'example', 1];
        $steps[] = ['map', 'promoted', ConstructorPromotionExample::class, $row];
        $steps[] = ['dump', 'promoted', 1];
        $steps[] = ['clear'];
    }
    $backend('mapDateTimeHandlesDifferentFieldEvaluations' . $suffix, $dates + ['steps' => $steps]);
    $plain = [
        $date('@1365866253'), true, false, null, 'RANDOM string', ['a', 'b', 'c'], [['a', 'b'], 'c'], 1234, 1234.56, 100000.0,
        $enum(StringBackedEnum::ONE), $enum(IntegerBackedEnum::ONE), $json('{"a":1}'), $ref('blog'), $ref('storage'),
        $date('2013-04-15 09:30:00', CustomDateTime::class),
    ];
    $columns = ['datetimeInt', 'datetimeDatetime', 'datetimeText', 'customDate'];
    $backend('getPlainValue' . $suffix, $dates + ['steps' => [
        ...$newBlog('x'),
        ['call', 'blog', '_setProperty', ['uid', 5]],
        ['new', 'storage', ObjectStorage::class],
        ['call', 'storage', 'attach', [$ref('blog')]],
        ...array_map(static fn(mixed $value): array => ['plain', $value], $plain),
        ...array_map(static fn(string $column): array => ['plain', $date('2013-04-15T09:30:01+02:00'), DateExample::class, $column], $columns),
        ...array_map(static fn(string $column): array => ['plain', null, DateExample::class, $column], $columns),
    ]]);
    $times = [];
    foreach ([[DateExampleRepository::class, 'datetime', \DateTime::class], [DateTimeImmutableExampleRepository::class, 'datetimeImmutable', \DateTimeImmutable::class]] as [$repository, $prefix, $class]) {
        foreach (['Int', 'Datetime', 'Text'] as $type) {
            foreach (['equals', 'greaterThan', 'greaterThanOrEqual', 'lessThan', 'lessThanOrEqual'] as $operator) {
                foreach (['55', '56', '57'] as $seconds) {
                    $times[] = ['query', $repository, ['matching' => [$operator, $prefix . $type, $date('2025-01-20T14:18:' . $seconds, $class)]]];
                }
            }
        }
    }
    $backend('queryForDateTime' . $suffix, ['data' => ['Fixtures/QueryParserTestImport.csv']] + $dates + ['steps' => $times]);
}

// DataMapperTest

$backend('mapMapsArrayToObjectFromPersistence', ['data' => [], 'steps' => [
    ['map', 'first', Blog::class, [['uid' => 1234, 'title' => 'From persistence']]],
    ['map', 'second', Blog::class, [['uid' => 1234, 'title' => 'Already persisted']]],
    ['dump', 'second', 1],
    ['map', 'other', Blog::class, [['uid' => 1235]]],
    ['dump', 'other', 1],
    ['map', 'post', Post::class, [['uid' => 123, 'blog' => '']]],
    ['dump', 'post', 1],
    ['map', 'child', Post::class, [['uid' => 234, 'blog' => 1234]]],
    ['call', 'child', 'getBlog'],
    ['map', 'blog', Blog::class, [['uid' => 123, 'posts' => 0]]],
    ['call', 'blog', 'getPosts', [], 'posts'],
    ['count', 'posts'],
]]);
$backend('thawPropertiesThawsBackedEnum', ['data' => [], 'steps' => [
    ['map', 'example', DataMapperExample::class, [['uid' => 1, 'string_backed_enum' => 'One', 'nullable_string_backed_enum' => 'One', 'integer_backed_enum' => 1, 'nullable_integer_backed_enum' => 1]]],
    ['dump', 'example', 1],
    ['map', 'nullable', DataMapperExample::class, [['uid' => 2, 'nullable_string_backed_enum' => 'Invalid', 'nullable_integer_backed_enum' => 0]]],
    ['dump', 'nullable', 1],
    ['map', 'invalid', DataMapperExample::class, [['uid' => 3, 'string_backed_enum' => 'Invalid']]],
    ['map', 'invalid', DataMapperExample::class, [['uid' => 4, 'integer_backed_enum' => 7]]],
    ['map', 'invalid', DataMapperExample::class, [['uid' => 5, 'integer_backed_enum' => '1']]],
]]);
$backend('thawPropertiesSetsPropertyValues', ['data' => [], 'steps' => [
    ['map', 'example', DataMapperExample::class, [[
        'uid' => '1234', 'first_property' => 'firstValue', 'second_property' => 1234, 'third_property' => 1.234, 'fourth_property' => false,
        'uninitialized_string_property' => 'foo', 'uninitialized_date_time_property' => 0, 'uninitialized_mandatory_date_time_property' => 0, 'initialized_date_time_property' => 0,
    ]]],
    ['dump', 'example', 1],
    ['map', 'example', DataMapperExample::class, [['uid' => '1235', 'unknown_type' => 'What am I?']]],
    ['map', 'union', TtContentWithCType::class, [['uid' => 1, 'header' => 'Header', 'CType' => 'text']]],
    ['map', 'private', ConstructorPromotionExample::class, [['uid' => 1, 'first_property' => 'private']]],
    ['map', 'comment', RestrictedComment::class, [['uid' => 123, 'content' => 'abc', 'customhidden' => 1, 'customstarttime' => 1449066092, 'customendtime' => 1449067092, 'customfegroup' => '-1']]],
    ['dump', 'comment', 1],
    ['map', 'hydrated', HydrationFixtureEntity::class, [['uid' => 1]]],
]]);
$backend('relations of mapped rows', ['data' => ['Generic/Mapper/Fixtures/DataMapperTestImport.csv'], 'steps' => [
    ['map', 'blog', Blog::class, [['uid' => 1234, 'administrator' => 1]]],
    ['call', 'blog', 'getAdministrator', [], 'administrator'],
    ['plain', $ref('administrator')],
    ['call', 'blog', '_isDirty'],
    ['map', 'missing', Blog::class, [['uid' => 1235, 'administrator' => 99]]],
    ['call', 'missing', 'getAdministrator', [], 'proxy'],
    ['call', 'proxy', '_loadRealInstance'],
    ['path', 'missing.administrator'],
    // foreign_default_sortby is "uid desc"
    ['find', 'post', PostRepository::class, 1],
    ['call', 'post', 'getComments', [], 'comments'],
    ['count', 'comments'],
    ['call', 'comments', 'toArray'],
]]);
$both('customRestrictionFieldsAreMappedFromPersistence', ['data' => [], 'steps' => [
    ['new', 'comment', RestrictedComment::class],
    ['call', 'comment', 'setPid', [1]],
    ['call', 'comment', 'setContent', ['abc']],
    ['call', 'comment', 'setCustomhidden', [true]],
    ['call', 'comment', 'setCustomstarttime', [$date('@1449066092')]],
    ['call', 'comment', 'setCustomendtime', [$date('@1449067092')]],
    ['call', 'comment', 'setCustomfegroup', ['-1']],
    ['add', 'comment'],
    ['persist'],
    ['clear'],
    ['byIdentifier', 'found', RestrictedComment::class, 1],
    ['find', 'found', RestrictedCommentRepository::class, 1],
    ...array_map(static fn(array $settings): array => ['query', RestrictedCommentRepository::class, ['settings' => ['respectStoragePage' => false] + $settings, 'orderings' => [['uid', 'ASC']]]], [
        ['ignoreEnableFields' => false],
        ['ignoreEnableFields' => true],
        ['ignoreEnableFields' => true, 'enableFieldsToBeIgnored' => ['disabled']],
        ['ignoreEnableFields' => true, 'enableFieldsToBeIgnored' => ['disabled', 'endtime']],
        ['ignoreEnableFields' => true, 'enableFieldsToBeIgnored' => ['disabled', 'starttime', 'endtime', 'fe_group']],
        ['ignoreEnableFields' => true, 'includeDeleted' => true],
    ]),
]]);

// BackendTest, Typo3DbBackendTest

$backend('persistingNullForPropertyWithoutTypeStoresNull', ['data' => [], 'steps' => [
    ['new', 'example', UntypedPropertyExample::class],
    ['call', 'example', 'setUntyped', ['value']],
    ['add', 'example'],
    ['persist'],
    ['call', 'example', 'setUntyped', [null]],
    ['update', 'example'],
    ['persist'],
]]);
$backend('insertRelationInRelationtableSetsMmMatchFieldsInRow', ['data' => ['Generic/Fixtures/BackendTest/insertRelationInRelationtableSetsMmMatchFieldsInRowImport.csv'], 'steps' => [
    ['byIdentifier', 'post', Post::class, 1],
    ['byIdentifier', 'tag', Tag::class, 2],
    ...$addTags('tag'),
    ...$persistPost,
]]);
$backend('getIdentifierByObject', ['data' => ['Generic/Fixtures/BackendTest/getIdentifierByObjectReturnsIdentifierForLazyObjectImport.csv'], 'steps' => [
    ['byIdentifier', 'blog', Blog::class, 1],
    ['call', 'blog', 'getAdministrator', [], 'proxy'],
    ['identifier', 'proxy'],
    ['identifier', 'blog'],
    ['new', 'new', Blog::class],
    ['identifier', 'new'],
    ['isNew', 'new'],
    ['isNew', 'blog'],
    ['update', 'new'],
    ['byIdentifier', 'administrator', Administrator::class, 1],
    ['dump', 'administrator', 2],
]]);
$both('uidOfAlreadyPersistedValueObjectIsDeterminedCorrectly', ['data' => ['Generic/Storage/Fixtures/Typo3DbBackendTestImport.csv'], 'steps' => [
    ['new', 'tag', Tag::class, ['Tag10']],
    ['add', 'tag'],
    ['persist'],
    ['call', 'tag', 'getUid'],
    ['new', 'entry', RegistryEntry::class],
    ['call', 'entry', 'setName', ['entry']],
    ['add', 'entry'],
    ['new', 'same', RegistryEntry::class],
    ['call', 'same', 'setName', ['entry']],
    ['add', 'same'],
    ['persist'],
    ['call', 'same', 'getUid'],
]]);

// CountTest, InTest, OperatorTest, QueryParserTest

$count = ['data' => ['Fixtures/CountTestImport.csv']];
$both('counts', $count + ['steps' => [
    ['query', PostRepository::class, []],
    ['query', PostRepository::class, ['limit' => 15, 'offset' => 6]],
    ['query', PostRepository::class, ['limit' => 15, 'offset' => 19]],
    ['query', PostRepository::class, ['limit' => 4]],
    ['query', PostRepository::class, ['limit' => 4, 'offset' => 11]],
    ['query', PostRepository::class, ['limit' => 0]],
    ['query', PostRepository::class, ['offset' => -1]],
    ['query', PostRepository::class, ['matching' => ['in', 'uid', [1, 2, 3]]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'blog.title', 'Blog1']]],
    ['query', PostRepository::class, ['matching' => ['equals', 'relatedPosts.title', 'Post2']]],
    ['query', PostRepository::class, ['matching' => ['or', ['equals', 'tags.uid', 1], ['equals', 'tags.uid', 2]]]],
    ['query', PersonRepository::class, ['matching' => ['and', ['equals', 'tags.name', 'TagForAuthor1'], ['equals', 'tagsSpecial.name', 'SpecialTagForAuthor1']]]],
    ['query', PersonRepository::class, ['matching' => ['or', ['equals', 'tags.name', 'TagForAuthor1'], ['equals', 'tagsSpecial.name', 'SpecialTagForAuthor1']]]],
]]);
$in = static fn(string $property, array $values): array => ['query', PostRepository::class, ['matching' => ['in', $property, $values]]];
$both('in conditions', ['data' => ['Fixtures/InTestImport.csv'], 'steps' => [
    ['find', 'one', BlogRepository::class, 1],
    ['find', 'two', BlogRepository::class, 2],
    $in('uid', []),
    $in('blog', [$ref('one'), $ref('two')]),
    $in('blog', [$ref('one')]),
    ['call', 'one', 'getPosts', [], 'lazy'],
    ['result', 'result', BlogRepository::class, ['matching' => ['in', 'uid', [1, 2]]]],
    ['query', PostRepository::class, ['matching' => ['in', 'blog', $ref('result')]]],
    ['query', PostRepository::class, ['matching' => ['in', 'uid', $ref('lazy')]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'blog', $ref('two')]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'blog', 1.5]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'hidden', true]]],
]]);
$both('operators', ['data' => ['Fixtures/OperatorTestImport.csv'], 'steps' => [
    ['query', PostRepository::class, ['matching' => ['equals', 'title', null]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'title', 'PoSt1']]],
    ['query', PostRepository::class, ['matching' => ['equals', 'title', 'PoSt1', false]]],
    ['query', PostRepository::class, ['matching' => ['between', 'uid', 3, 5], 'orderings' => [['uid', 'ASC']]]],
    ['query', PostRepository::class, ['matching' => ['like', 'title', 'POST%']]],
    ['query', PostRepository::class, ['matching' => ['not', ['like', 'title', 'post%']]]],
    ['query', PostRepository::class, ['matching' => ['and']]],
    ['query', PostRepository::class, ['matching' => ['or']]],
    ['query', PostRepository::class, ['matching' => ['and', ['equals', 'uid', 1]]]],
    ['query', PostRepository::class, ['matching' => ['or', ['equals', 'uid', 1]]]],
    ['query', PostRepository::class, ['matching' => ['and', ['greaterThan', 'uid', 1], ['lessThan', 'uid', 9], ['not', ['equals', 'uid', 5]], ['or', ['equals', 'blog', 1], ['equals', 'blog', 2], ['equals', 'blog', 3]]]]],
    ['query', PostRepository::class, ['matching' => ['contains', 'title', 'x']]],
    ['query', PostRepository::class, ['matching' => ['contains', 'tags', null]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'missing.title', 'x']]],
    ['query', PostRepository::class, ['matching' => ['equals', 'title.uid', 'x']]],
    ['query', PostRepository::class, ['matching' => ['equals', 'missingColumn', 'x']]],
    ['query', PostRepository::class, ['statement' => ['SELECT * FROM ' . POST . ' WHERE uid IN (?, ?) ORDER BY uid', [2, 3]]]],
    ['query', PostRepository::class, ['statement' => ['SELECT * FROM ' . POST . ' WHERE title = :title', ['title' => 'Post2']]]],
    ['query', PostRepository::class, ['statement' => ['SELECT * FROM tx_missing', []]]],
]]);
$parser = ['data' => ['Fixtures/QueryParserTestImport.csv']];
$both('query parser', $parser + ['steps' => [
    ['query', PostRepository::class, ['matching' => ['and', ['equals', 'blog', 3], ['or', ['equals', 'tags.name', 'Tag12'], ['equals', 'author.tags.name', 'TagForAuthor1']]]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'tags.name', 'Tag12']]],
    ['query', AdministratorRepository::class, ['matching' => ['equals', 'usergroup.title', 'Group A']]],
    ['query', PostRepository::class, ['matching' => ['equals', 'author.firstname', 'Author']]],
    ['query', PostRepository::class, ['matching' => ['or', ['equals', 'tags.name', 'Tag12'], ['equals', 'tags.name', 'Tag11']]]],
    ['query', PostRepository::class, ['matching' => ['and', ['equals', 'blog', 3], ['equals', 'tags.name', 'Tag12'], ['equals', 'author.tags.name', 'TagForAuthor1']]]],
    ['query', AdministratorRepository::class, ['matching' => ['contains', 'usergroup', 1]]],
    ['query', BlogRepository::class, ['matching' => ['contains', 'posts', 2]]],
    ['query', BlogRepository::class, ['matching' => ['or', ['like', 'description', '%w/o%'], ['like', 'posts.title', '%w/o%']]]],
    ['query', BlogRepository::class, ['matching' => ['contains', 'posts.tags', 1]]],
    ['query', PersonRepository::class, ['matching' => ['equals', 'salutation', $enum(Salutation::MR)]]],
    ['query', PostRepository::class, ['matching' => ['equals', 'additionalInfo.name', 'x']]],
    ['query', PostRepository::class, ['matching' => ['equals', 'additionalComments.content', 'x']]],
    ['query', PostRepository::class, ['matching' => ['in', 'categories.uid', [1, 2]], 'orderings' => [['categories.title', 'ASC'], ['uid', 'ASC']]]],
    ['find', 'post', PostRepository::class, 1],
    ['call', 'post', 'getCategories'],
]]);
$ignore = static fn(bool $enable, bool $deleted, array $fields = []): array => ['ignoreEnableFields' => $enable, 'includeDeleted' => $deleted, 'enableFieldsToBeIgnored' => $fields];
$language = static fn(int $id, string $overlay = FLOATING, array $fallback = []): array => ['language' => [$id, $id, $overlay, $fallback]];
$withoutPage = ['respectStoragePage' => false];
$settings = [
    [],
    $withoutPage,
    ['respectSysLanguage' => false],
    ['storagePageIds' => [42, 27]],
    ['storagePageIds' => []],
    $ignore(true, true),
    $ignore(true, false),
    $ignore(true, false, ['fe_group']),
    $ignore(true, false, ['disabled']),
    $ignore(true, true, ['disabled']),
    $ignore(false, false),
    $ignore(false, true),
    ...array_map(static fn(array $aspect): array => $withoutPage + $aspect, [
        $language(1, FREE), $language(1, MIXED), $language(1, ON), $language(1), $language(1, MIXED, [2, 0]), $language(0, FREE), $language(0, MIXED),
    ]),
    $withoutPage + $language(1) + $ignore(true, false),
    $withoutPage + $language(1, MIXED) + $ignore(false, false),
];
$settingSteps = array_map(static fn(array $setting): array => ['query', BlogRepository::class, ['settings' => $setting, 'matching' => ['equals', 'title', 'Blog1']]], $settings);
$both('query settings', $parser + ['steps' => $settingSteps]);
$both('query settings without constraint', $parser + ['steps' => array_map(static fn(array $setting): array => ['query', RegistryEntryRepository::class, ['settings' => $setting]], $settings)]);
$both('query settings of a table without delete field', $parser + ['tca' => [[[BLOG, 'ctrl', 'delete'], null]], 'steps' => $settingSteps]);
$both('query settings of a table with end time', $parser + [
    'tca' => [
        [[BLOG, 'ctrl', 'enablecolumns', 'endtime'], 'tstamp'],
        [[BLOG, 'ctrl', 'enablecolumns', 'starttime'], 'crdate'],
        [[BLOG, 'columns', 'tstamp'], ['config' => ['type' => 'datetime']]],
        [[BLOG, 'columns', 'crdate'], ['config' => ['type' => 'datetime']]],
    ],
    'steps' => $settingSteps,
]);
foreach ([1, 0, -1, 2] as $rootLevel) {
    $both('root level ' . $rootLevel, $parser + ['tca' => [[[BLOG, 'ctrl'], ['rootLevel' => $rootLevel]]], 'steps' => [
        ['query', BlogRepository::class, []],
        ['query', BlogRepository::class, ['settings' => ['storagePageIds' => [42, 27], 'respectStoragePage' => true]]],
        ['query', BlogRepository::class, ['settings' => ['storagePageIds' => [], 'respectStoragePage' => true]]],
    ]]);
}
$order = static fn(array ...$orderings): array => ['query', BlogRepository::class, ['settings' => $withoutPage, 'orderings' => $orderings]];
$both('orderings', ['data' => ['Generic/Storage/Fixtures/Typo3DbQueryParserTestImport.csv'], 'steps' => [
    $order(['title', 'DESC'], ['description', 'ASC']),
    $order([['concat', 'title', 'description'], 'ASC']),
    $order([['trim', 'title'], 'DESC']),
    $order([['coalesce', 'subtitle', 'title'], 'ASC']),
    $order([['concat', ['trim', 'title'], ['trim', 'description']], 'ASC'], [['trim', 'title'], 'ASC']),
    $order(['posts.title', 'DESC'], ['uid', 'ASC']),
    ['query', BlogRepository::class, ['settings' => $withoutPage, 'matching' => ['like', 'title', '%BlOg%']]],
]]);

// Enable fields

$tagsOfPost = static fn(array $settings): array => ['query', Tag::class, [
    'settings' => ['respectStoragePage' => false] + $settings,
    'join' => ['tx_blogexample_domain_model_tag_mm', 'uid_local', Tag::class, 'tx_blogexample_domain_model_tag'],
    'matching' => ['equals', 'uid_foreign', 1],
    'orderings' => [['sorting', 'ASC']],
]];
$both('mm relations and enable fields', ['data' => ['Fixtures/MmRelationEnableFieldsTestImport.csv'], 'steps' => [
    $tagsOfPost(['ignoreEnableFields' => false]),
    $tagsOfPost(['ignoreEnableFields' => true]),
    $tagsOfPost(['ignoreEnableFields' => true, 'enableFieldsToBeIgnored' => ['disabled']]),
    ['find', 'post', PostRepository::class, 1],
    ['dump', 'post', 2],
]]);
$visible = static fn(string $repository, array $constraint, array $settings = ['ignoreEnableFields' => false]): array => ['query', $repository, [
    'settings' => ['respectStoragePage' => false] + $settings,
    'matching' => $constraint,
    'orderings' => [['uid', 'ASC']],
]];
$both('relation constraints and enable fields', ['data' => ['Fixtures/RelationConstraintEnableFieldsTestImport.csv'], 'steps' => [
    $visible(BlogRepository::class, ['or', ['like', 'title', 'Blog%'], ['like', 'posts.title', 'does not match']]),
    $visible(BlogRepository::class, ['like', 'posts.title', '%post']),
    $visible(PostRepository::class, ['or', ['like', 'title', 'Article%'], ['equals', 'author.lastname', 'does not match']]),
    $visible(PostRepository::class, ['equals', 'author.lastname', 'Person']),
    $visible(PostRepository::class, ['or', ['like', 'title', 'Article%'], ['equals', 'tags.name', 'does not match']]),
    $visible(PostRepository::class, ['like', 'tags.name', '%tag']),
    ['query', PostRepository::class, ['settings' => ['respectStoragePage' => false], 'orderings' => [['author.firstname', 'ASC'], ['uid', 'ASC']]]],
    ...array_map(static fn(array $settings): array => $visible(BlogRepository::class, ['like', 'posts.title', '%post'], $settings), [
        $ignore(true, false), $ignore(true, false, ['disabled']), $ignore(true, false, ['starttime']), $ignore(true, true),
    ]),
]]);
foreach ([1, 2, null] as $user) {
    $scenarios['access restricted records of user ' . ($user ?? 'nobody')] = [
        'application' => 'frontend',
        'data' => ['Fixtures/EnableFieldsTestImport.csv'],
        'groups' => $user === null ? [0, -1] : [0, -2, $user],
        'steps' => [
            ['query', BlogRepository::class, ['settings' => ['storagePageIds' => [1]]]],
            ['query', BlogRepository::class, ['settings' => ['respectStoragePage' => false]]],
            ...array_map(static fn(int $uid): array => ['find', 'blog', BlogRepository::class, $uid], [1, 2, 3]),
        ],
    ];
}

// Languages

$translations = ['data' => ['Fixtures/TranslationTestImport.csv'], 'language' => [0, 0, FREE, []]];
$translated = static fn(array $settings, array $spec = []): array => ['query', PostRepository::class, $spec + ['settings' => $settings + ['storagePageIds' => [1], 'respectSysLanguage' => true, 'ignoreEnableFields' => false], 'orderings' => [['title', 'ASC']]]];
$aspects = [$language(0, FREE), $language(1, FREE), $language(2, FREE), $language(1, ON), $language(2, ON), $language(1, MIXED), $language(2, MIXED), $language(1), $language(2, ON, [1, 0]), $language(2, MIXED, [1])];
$steps = [];
foreach ($aspects as $aspect) {
    $steps = [
        ...$steps,
        $translated($aspect),
        ['clear'],
        $translated(['respectSysLanguage' => false] + $aspect, ['matching' => ['in', 'uid', [4]]]),
        ['clear'],
        $translated($aspect, ['matching' => ['in', 'uid', [12, 1]]]),
        ['clear'],
        $translated($aspect, ['matching' => ['equals', 'title', 'GR:Post1']]),
        ['clear'],
        $translated($aspect, ['matching' => ['equals', 'blog.title', 'Blog1']]),
        ['clear'],
        $translated($aspect, ['orderings' => [['blog.title', 'ASC'], ['uid', 'ASC']]]),
        ['clear'],
        $translated(['respectStoragePage' => false] + $aspect, ['matching' => ['equals', 'tags.name', 'Tag1'], 'dump' => 2]),
        ['clear'],
        $translated(['ignoreEnableFields' => true] + $aspect, ['orderings' => [['uid', 'ASC']]]),
        ['clear'],
    ];
}
$both('translations', $translations + ['steps' => $steps]);

$localized = ['data' => ['Fixtures/QueryLocalizedDataTestImport.csv'], 'configuration' => ['persistence' => ['storagePid' => 20]] + $plugin];
$steps = [];
foreach ($aspects as $aspect) {
    $steps[] = ['language', ...$aspect['language']];
    foreach ([2, 11, 1, 15] as $uid) {
        $steps = [
            ...$steps,
            ['clear'],
            ['find', 'post', PostRepository::class, $uid],
            ['dump', 'post', 2],
            ['clear'],
            ['query', PostRepository::class, ['settings' => $aspect, 'matching' => ['equals', 'uid', $uid], 'dump' => 2]],
        ];
    }
}
$both('findByUid in languages', $localized + ['steps' => $steps]);
$steps = [];
foreach ($aspects as $aspect) {
    $steps = [
        ...$steps,
        ['query', PostRepository::class, ['settings' => $aspect, 'orderings' => [['content', 'ASC'], ['uid', 'ASC']], 'limit' => 5, 'offset' => 0, 'dump' => 2]],
        ['clear'],
        ['query', PostRepository::class, ['settings' => $aspect, 'matching' => ['or', ['like', 'tags.name', '%A'], ['like', 'tags.name', 'Tag3']], 'orderings' => [['uid', 'ASC']], 'dump' => 2]],
        ['clear'],
        ['query', BlogRepository::class, ['settings' => ['respectSysLanguage' => false] + $aspect, 'orderings' => [['uid', 'ASC']], 'dump' => 2]],
        ['clear'],
    ];
}
$both('localized posts', $localized + ['steps' => $steps]);
$both('changing translated objects', $localized + ['language' => [1, 1, ON, []], 'steps' => [
    ['find', 'post', PostRepository::class, 2],
    ['call', 'post', 'setTitle', ['Changed translation']],
    ['call', 'post', 'getTags', [], 'tags'],
    ['item', 'tag', 'tags', 0],
    ['call', 'post', 'removeTag', [$ref('tag')]],
    ['new', 'new', Tag::class, ['New tag']],
    ...$addTags('new'),
    ['new', 'comment', Comment::class],
    ['call', 'comment', 'setDate', [$date('@' . TIME)]],
    ['call', 'comment', 'setContent', ['On a translation']],
    ['call', 'post', 'addComment', [$ref('comment')]],
    ['update', 'post', PostRepository::class],
    ['persist'],
    ['clear'],
    ['find', 'post', PostRepository::class, 2],
    ['dump', 'post', 2],
    ['remove', 'post', PostRepository::class],
    ['persist'],
]]);

$hiddenTranslations = ['data' => ['Fixtures/QueryIgnoreEnableFieldsTranslationTestImport.csv'], 'configuration' => ['persistence' => ['storagePid' => 20]] + $plugin];
$steps = [];
foreach ([ON, MIXED] as $overlay) {
    foreach ([$ignore(false, false), $ignore(true, false), $ignore(true, false, ['disabled']), $ignore(true, false, ['starttime'])] as $setting) {
        $steps[] = ['query', PostRepository::class, ['settings' => $setting + $language(1, $overlay), 'orderings' => [['uid', 'ASC']]]];
        $steps[] = ['clear'];
    }
}
$both('hidden translations', $hiddenTranslations + ['steps' => $steps]);
$comment = static fn(int $uid, string $content, array $fields = []): array => ['tx_blogexample_domain_model_restrictedcomment', ['uid' => $uid, 'pid' => 1, 'content' => $content, 'customfegroup' => ''] + $fields];
$translation = static fn(int $parent, array $fields): array => ['customsyslanguageuid' => 1, 'custom_l10182342n_parent' => $parent] + $fields;
$steps = [];
foreach ([ON, MIXED] as $overlay) {
    foreach ([[], ['disabled'], ['starttime'], ['endtime'], ['fe_group']] as $fields) {
        $steps[] = ['query', RestrictedComment::class, ['settings' => $withoutPage + $ignore(true, false, $fields) + $language(1, $overlay), 'orderings' => [['uid', 'ASC']]]];
        $steps[] = ['clear'];
    }
}
$both('scheduled translations', ['data' => [], 'rows' => [
    $comment(1, 'hidden'),
    $comment(2, 'hidden, translated', $translation(1, ['customhidden' => 1])),
    $comment(3, 'later'),
    $comment(4, 'later, translated', $translation(3, ['customstarttime' => TIME + 1000])),
    $comment(5, 'over'),
    $comment(6, 'over, translated', $translation(5, ['customendtime' => TIME - 1000])),
], 'steps' => $steps]);
$tagRow = static fn(int $uid, string $name, array $fields): array => ['tx_blogexample_domain_model_tag', ['uid' => $uid, 'pid' => 0, 'name' => $name] + $fields];
$steps = [];
foreach (['hidden', 'deleted', 'version', 'live'] as $name) {
    $steps = [...$steps, ['new', 'tag', Tag::class, [$name]], ['add', 'tag'], ['persist'], ['call', 'tag', 'getUid']];
}
$both('value objects with invisible rows', ['data' => [], 'rows' => [
    $tagRow(1, 'hidden', ['hidden' => 1]),
    $tagRow(2, 'deleted', ['deleted' => 1]),
    $tagRow(3, 'version', ['t3ver_wsid' => 1, 't3ver_oid' => 4]),
    $tagRow(4, 'live', []),
], 'steps' => $steps]);

$steps = [];
foreach ([[0, 0, ON, []], [1, 1, ON, []]] as $aspect) {
    $steps[] = ['language', ...$aspect];
    foreach ([100, 300, 400] as $uid) {
        $steps[] = ['find', 'post', PostRepository::class, $uid];
        $steps[] = ['clear'];
    }
}
$both('translations of hidden and deleted records', ['data' => ['Fixtures/QueryHiddenTranslatedRecordsTestImport.csv'], 'configuration' => ['persistence' => ['storagePid' => 20]] + $plugin, 'steps' => $steps]);

$steps = [];
foreach ([MIXED, ON] as $overlay) {
    $steps = [
        ...$steps,
        ['language', 2, 2, $overlay, [1, 0]],
        ['clear'],
        ['find', 'post', PostRepository::class, 1],
        ['dump', 'post', 2],
        ['clear'],
        ['query', PostRepository::class, ['settings' => ['storagePageIds' => [2], 'respectSysLanguage' => true], 'matching' => ['equals', 'uid', 1], 'dump' => 2]],
    ];
}
$both('relations with a fallback chain', ['data' => ['Fixtures/RelationsOfRecordFoundByUidWithFallbackChain/Posts.csv'], 'configuration' => ['persistence' => ['storagePid' => 2]] + $plugin, 'steps' => $steps]);
$both('children of records in all languages', ['data' => ['Fixtures/parentChildTranslationExampleData.csv'], 'steps' => [
    ['query', MainRepository::class, ['dump' => 3]],
    ['clear'],
    ['query', MainRepository::class, ['settings' => ['storagePageIds' => [1], 'respectSysLanguage' => true] + $language(1, FREE), 'dump' => 3]],
    ['clear'],
    ['query', MainRepository::class, ['settings' => ['storagePageIds' => [1], 'respectSysLanguage' => true] + $language(5, MIXED, [1]), 'dump' => 3]],
]]);

// RepositoryTest

$repository = ['data' => ['Fixtures/RepositoryTestImport.csv']];
$both('repositories', $repository + ['steps' => [
    ['findAll', 'all', PostRepository::class],
    ['count', 'all'],
    ['iterate', 'all'],
    ...array_map(static fn(array $criteria): array => ['findBy', 'posts', PostRepository::class, $criteria], [['blog' => 1], ['blog' => 2], ['blog' => 3], ['blog' => 1, 'author' => 1], []]),
    ['findBy', 'posts', PostRepository::class, ['blog' => 1, 'author' => 1], ['title' => 'DESC']],
    ['findBy', 'posts', PostRepository::class, [], ['blog.uid' => 'ASC', 'title' => 'DESC']],
    ['findBy', 'posts', PostRepository::class, ['author' => 1], ['uid' => 'DESC'], 3],
    ['findBy', 'posts', PostRepository::class, ['author' => 1], ['uid' => 'DESC'], 3, 1],
    ['path', 'posts.0.title'],
    ['path', 'posts.7'],
    ['count', 'posts'],
    ['render', '<f:for each="{posts}" as="post">{post.uid}:{post.title};</f:for>{posts -> f:count()}<f:if condition="{posts}">yes</f:if>{posts.1.blog.title}'],
    ['findOneBy', 'post', PostRepository::class, ['uid' => 1]],
    ['findOneBy', 'post', PostRepository::class, ['uid' => 100]],
    ['findOneBy', 'post', PostRepository::class, ['blog' => 1, 'author' => 1], ['title' => 'DESC']],
    ['countBy', PostRepository::class, ['blog' => 1]],
    ['countBy', PostRepository::class, ['blog' => 1, 'author' => 3]],
    ['find', 'post', PostRepository::class, 1],
    ['find', 'blog', BlogRepository::class, 1],
    ['add', 'blog', PostRepository::class],
    ['remove', 'blog', PostRepository::class],
    ['update', 'blog', PostRepository::class],
    ['query', DummyRepository::class, []],
    ['query', CategoryRepository::class, []],
]]);
$both('cache tags', $repository + ['features' => ['frontend.cache.autoTagging' => true], 'steps' => [
    ['findAll', 'all', BlogRepository::class],
    ['iterate', 'all'],
    ['findBy', 'posts', PostRepository::class, ['blog' => 2]],
    ['countBy', PostRepository::class, ['blog' => 1]],
    ['findAll', 'all', MainRepository::class],
    ['query', PostRepository::class, ['settings' => ['storagePageIds' => [0, 3]], 'limit' => 2]],
    ['find', 'post', PostRepository::class, 1],
    ['call', 'post', 'getTags', [], 'tags'],
    ['count', 'tags'],
]]);
$both('removing objects', $relation + ['steps' => [
    ['find', 'blog', BlogRepository::class, 1],
    ['find', 'post', PostRepository::class, 1],
    // A copy is not known to the session.
    ['clone', 'copy', 'post'],
    ['remove', 'copy', PostRepository::class],
    ['persist'],
    ['remove', 'post', PostRepository::class],
    ['persist'],
    ['identifier', 'post'],
    ['find', 'gone', PostRepository::class, 1],
    // Posts are removed with their blog.
    ['call', 'blog', 'getPosts', [], 'posts'],
    ['count', 'posts'],
    ['remove', 'blog', BlogRepository::class],
    ['persist'],
    ['new', 'new', Blog::class],
    ['add', 'new'],
    ['remove', 'new'],
    ['persist'],
    ['remove', 'new'],
    ['persist'],
]]);
$backend('removing objects without delete field', $relation + ['tca' => [[[POST, 'ctrl', 'delete'], null]], 'steps' => [
    ['find', 'post', PostRepository::class, 1],
    ['remove', 'post', PostRepository::class],
    ['persist'],
]]);

// IsDirtyTest

$both('dirty objects from the database', ['data' => ['Fixtures/IsDirtyTestImport.csv'], 'steps' => [
    ['find', 'three', BlogRepository::class, 3],
    ['call', 'three', '_isDirty'],
    ['call', 'three', 'getAdministrator', [], 'proxy'],
    ['find', 'administrator', AdministratorRepository::class, 3],
    ['call', 'three', 'setAdministrator', [$ref('administrator')]],
    ['call', 'three', '_isDirty'],
    ['call', 'three', '_memorizeCleanState'],
    ['call', 'three', '_setProperty', ['administrator', $ref('proxy')]],
    ['call', 'three', '_isDirty'],
    ['find', 'two', BlogRepository::class, 2],
    ['call', 'two', 'getAdministrator', [], 'other'],
    ['call', 'three', '_setProperty', ['administrator', $ref('other')]],
    ['call', 'three', '_isDirty'],
    ['update', 'three', BlogRepository::class],
    ['persist'],
    ['new', 'new', Administrator::class],
    ['call', 'three', 'setAdministrator', [$ref('new')]],
    ['call', 'three', '_isDirty'],
    ['update', 'three', BlogRepository::class],
    ['persist'],
    ['dump', 'three', 2],
]]);

// Other relations: comma separated, one to one, files, self references

$both('user groups', ['data' => ['Fixtures/QueryParserTestImport.csv'], 'steps' => [
    ['find', 'administrator', AdministratorRepository::class, 3],
    ['dump', 'administrator', 2],
    ['new', 'group', FrontendUserGroup::class, ['New group']],
    ['call', 'administrator', 'addUsergroup', [$ref('group')]],
    ['call', 'administrator', 'setLastlogin', [$date('@' . TIME)]],
    ['update', 'administrator'],
    ['persist'],
    ['call', 'administrator', 'getUsergroup', [], 'groups'],
    ['item', 'first', 'groups', 0],
    ['call', 'administrator', 'removeUsergroup', [$ref('first')]],
    ['call', 'group', 'addSubgroup', [$ref('first')]],
    ['update', 'administrator'],
    ['persist'],
    ['clear'],
    ['find', 'administrator', AdministratorRepository::class, 3],
    ['dump', 'administrator', 3],
]]);
$both('a post with everything', ['data' => ['Fixtures/QueryParserTestImport.csv'], 'steps' => [
    ...$post('post', 'Post with everything'),
    ['find', 'blog', BlogRepository::class, 2],
    ['call', 'post', 'setBlog', [$ref('blog')]],
    ['new', 'author', Person::class, ['Jane', 'Doe', 'jane@example.org']],
    ['new', 'authorTag', Tag::class, ['Tag of the author']],
    ['call', 'author', 'addTag', [$ref('authorTag')]],
    ['call', 'author', 'addTagSpecial', [$ref('authorTag')]],
    ['call', 'post', 'setAuthor', [$ref('author')]],
    ['call', 'post', 'setSecondAuthor', [$ref('author')]],
    ['new', 'info', Info::class],
    ['call', 'info', 'setName', ['Info']],
    ['call', 'post', 'setAdditionalInfo', [$ref('info')]],
    ['new', 'name', Info::class],
    ['call', 'name', 'setName', ['Name']],
    ['call', 'post', 'setAdditionalName', [$ref('name')]],
    ...array_merge(...array_map(static fn(string $comment, string $method): array => [
        ['new', $comment, Comment::class],
        ['call', $comment, 'setDate', [$date('@' . TIME)]],
        ['call', $comment, 'setContent', [$comment]],
        ['call', 'post', $method, [$ref($comment)]],
    ], ['c1', 'c2', 'a1', 'a2'], ['addComment', 'addComment', 'addAdditionalComment', 'addAdditionalComment'])),
    ['find', 'related', PostRepository::class, 3],
    ['call', 'post', 'addRelatedPost', [$ref('related')]],
    ['add', 'post', PostRepository::class],
    ['persist'],
    ['dump', 'post', 3],
    ['clear'],
    ['query', PostRepository::class, ['matching' => ['equals', 'title', 'Post with everything'], 'dump' => 3]],
    ['findOneBy', 'post', PostRepository::class, ['title' => 'Post with everything']],
    ['call', 'post', 'getAdditionalComments', [], 'additional'],
    ['count', 'additional'],
    ['item', 'first', 'additional', 0],
    ['call', 'post', 'removeAdditionalComment', [$ref('first')]],
    ['call', 'post', 'getComments', [], 'comments'],
    ['item', 'comment', 'comments', 0],
    ['call', 'post', 'removeComment', [$ref('comment')]],
    ['call', 'post', 'removeAllRelatedPosts'],
    ['call', 'post', 'getAuthor', [], 'author'],
    ['call', 'author', 'setFirstname', ['Janet']],
    ['update', 'post', PostRepository::class],
    ['persist'],
    ['clear'],
    ['findOneBy', 'post', PostRepository::class, ['title' => 'Post with everything']],
    ['dump', 'post', 3],
    ['remove', 'post', PostRepository::class],
    ['persist'],
]]);
$both('categories', $relation + ['steps' => [
    ['byIdentifier', 'one', ExtbaseCategory::class, 1],
    ['byIdentifier', 'two', ExtbaseCategory::class, 2],
    ['call', 'one', 'getParent'],
    ['call', 'one', 'setParent', [$ref('two')]],
    ['update', 'one'],
    ['persist'],
    ['clear'],
    ['byIdentifier', 'one', ExtbaseCategory::class, 1],
    ['call', 'one', '_getProperty', ['parent']],
    ['call', 'one', 'getParent'],
    ['dump', 'one', 2],
]]);
$files = [
    ['pages', ['uid' => 1, 'title' => 'Root']],
    ['sys_file_storage', ['uid' => 1, 'pid' => 0, 'name' => 'fileadmin', 'driver' => 'Local', 'is_online' => 1, 'is_browsable' => 1, 'is_public' => 1, 'configuration' => '']],
    ['sys_file', ['uid' => 5, 'storage' => 1, 'type' => 2, 'identifier' => '/one.jpg', 'extension' => 'jpg', 'mime_type' => 'image/jpeg', 'name' => 'one.jpg']],
    ['sys_file', ['uid' => 6, 'storage' => 1, 'type' => 2, 'identifier' => '/two.jpg', 'extension' => 'jpg', 'mime_type' => 'image/jpeg', 'name' => 'two.jpg']],
    ['tt_content', ['uid' => 1, 'pid' => 1, 'header' => 'Images', 'image' => 2, 'CType' => 'image', 'categories' => 0]],
    ['sys_file_reference', ['uid' => 7, 'pid' => 1, 'uid_local' => 5, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'image', 'sorting_foreign' => 2]],
    ['sys_file_reference', ['uid' => 8, 'pid' => 1, 'uid_local' => 6, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'image', 'sorting_foreign' => 1, 'title' => 'Two']],
    ['sys_file_reference', ['uid' => 9, 'pid' => 1, 'uid_local' => 6, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'media', 'sorting_foreign' => 1]],
];
$both('file references', ['data' => [], 'rows' => $files, 'steps' => [
    ['find', 'content', TtContentRepository::class, 1],
    ['call', 'content', 'getImage', [], 'images'],
    ['count', 'images'],
    ['call', 'images', 'toArray'],
    ['item', 'image', 'images', 0],
    ['dump', 'image', 1],
    ['path', 'image.originalResource'],
    ['call', 'image', 'getOriginalResource', [], 'resource'],
    ['call', 'resource', 'getUid'],
    ['call', 'resource', 'getTitle'],
    ['call', 'resource', 'getName'],
    ['byIdentifier', 'file', File::class, 5],
    ['call', 'file', 'getOriginalResource', [], 'original'],
    ['call', 'original', 'getName'],
    ['new', 'reference', FileReference::class],
    ['call', 'reference', 'setOriginalResource', [$ref('resource')]],
    ['call', 'images', 'attach', [$ref('reference')]],
    ['call', 'images', 'detach', [$ref('image')]],
    ['update', 'content'],
    ['persist'],
    ['clear'],
    ['find', 'content', TtContentRepository::class, 1],
    ['dump', 'content', 2],
]]);

$backend('workspaces', $relation + ['workspace' => 1, 'steps' => [
    ['query', BlogRepository::class, []],
    ['find', 'blog', BlogRepository::class, 1],
    ['new', 'new', Blog::class],
    ['add', 'new'],
    ['persist'],
]]);

return $scenarios;
