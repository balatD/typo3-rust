<?php

/*
 * Records for the Rust port of Extbase what ReflectionService reports about the classes of the
 * blog_example fixture extension, Extbase's own models and the classes of Showcase.php, the
 * initial state of their objects and the results of the scenarios in scenarios.php, which run
 * steps on domain objects, object storages, lazy proxies and error results.
 *
 * Usage: Build/Scripts/rustOracle.sh extbase
 */

use TYPO3\CMS\Core\Cache\Frontend\NullFrontend;
use TYPO3\CMS\Core\DataHandling\TableColumnType;
use TYPO3\CMS\Core\Utility\ClassNamingUtility;
use TYPO3\CMS\Extbase\Attribute\Authorize;
use TYPO3\CMS\Extbase\Attribute\RateLimit;
use TYPO3\CMS\Extbase\Domain\Model as ExtbaseModel;
use TYPO3\CMS\Extbase\DomainObject\DomainObjectInterface;
use TYPO3\CMS\Extbase\Error\Message;
use TYPO3\CMS\Extbase\Error\Result;
use TYPO3\CMS\Extbase\Persistence\Generic\LazyLoadingProxy;
use TYPO3\CMS\Extbase\Persistence\Generic\LazyObjectStorage;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\ColumnMap;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\ColumnMap\Relation;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\DataMap;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\DataMapper;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;
use TYPO3\CMS\Extbase\Reflection\ClassSchema\MethodParameter;
use TYPO3\CMS\Extbase\Reflection\ClassSchema\Property;
use TYPO3\CMS\Extbase\Reflection\ClassSchema\TypeAdapter;
use TYPO3\CMS\Extbase\Reflection\ReflectionService;
use TYPO3Fluid\Fluid\Core\Variables\StandardVariableProvider;
use TYPO3Fluid\Fluid\View\TemplateView;
use TYPO3Rust\ExtbaseOracle;
use TYPO3Tests\BlogExample\Controller;
use TYPO3Tests\BlogExample\Domain\Model;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';
require __DIR__ . '/Showcase.php';
error_reporting(E_ALL & ~E_DEPRECATED);

$reflectionService = new ReflectionService(new NullFrontend('extbase'), 'extbase');

/** @var array<string, object> $variables */
$variables = [];
$loads = [];

/** DataMapper without persistence: relations come from the step that created the proxy. */
class FakeDataMapper extends DataMapper
{
    public function __construct(private array $related, private Relation $relation) {}

    public function fetchRelated(DomainObjectInterface $parentObject, $propertyName, $fieldValue = '', $enableLazyLoading = true)
    {
        $GLOBALS['loads'][] = ['fetch', $propertyName, $fieldValue];
        return $this->related;
    }

    public function mapResultToPropertyValue(DomainObjectInterface $parentObject, $propertyName, $result)
    {
        return $result[0] ?? null;
    }

    public function countRelated(DomainObjectInterface $parentObject, $propertyName, $fieldValue = '')
    {
        $GLOBALS['loads'][] = ['count', $propertyName, $fieldValue];
        return count($this->related);
    }

    public function getDataMap($className): DataMap
    {
        global $loads;
        $columnMap = new ColumnMap('field', TableColumnType::INLINE, typeOfRelation: $this->relation);
        return new DataMap($className, 'table', columnMaps: ['posts' => $columnMap, 'comments' => $columnMap]);
    }

    public function getType($parentClassName, $propertyName)
    {
        return $GLOBALS['reflectionService']->getClassSchema($parentClassName)->getProperty($propertyName)->getPrimaryType()->getClassName();
    }
}

/** A value as JSON; objects held by a variable of the scenario appear by its name. */
function dump(mixed $value, bool $dates = true): mixed
{
    if (is_float($value)) {
        return ['float' => (string)$value];
    }
    if (is_array($value)) {
        return ['array' => array_map(
            static fn($key, $item) => [$key, dump($item, $dates)],
            array_keys($value),
            $value
        )];
    }
    if (!is_object($value)) {
        return $value;
    }
    $name = array_search($value, $GLOBALS['variables'], true);
    if ($name !== false) {
        return ['is' => $name];
    }
    if ($value instanceof \UnitEnum) {
        return ['enum' => $value::class . '::' . $value->name];
    }
    if ($value instanceof \DateTimeInterface) {
        return ['class' => $value::class] + ($dates ? ['timestamp' => $value->getTimestamp()] : []);
    }
    if ($value instanceof LazyLoadingProxy) {
        return ['proxy' => $value->_getTypeAndUidString()];
    }
    if ($value instanceof LazyObjectStorage && !$value->isInitialized()) {
        return ['lazy' => $value::class];
    }
    if ($value instanceof ObjectStorage) {
        $items = [];
        foreach ($value as $item) {
            $items[] = [dump($item, $dates), dump($value->getInfo(), $dates)];
        }
        return ['class' => $value::class, 'dirty' => $value->_isDirty(), 'items' => $items];
    }
    if ($value instanceof DomainObjectInterface) {
        return ['class' => $value::class, 'uid' => $value->getUid(), 'clone' => $value->_isClone()];
    }
    if ($value instanceof Message) {
        return [
            'class' => $value::class,
            'message' => $value->getMessage(),
            'code' => $value->getCode(),
            'arguments' => dump($value->getArguments()),
            'title' => $value->getTitle(),
        ];
    }
    return ['class' => $value::class];
}

function dumpType(TypeAdapter $type): array
{
    return [
        'builtin' => $type->getBuiltinType(),
        'class' => $type->getClassName(),
        'nullable' => $type->isNullable(),
        'collection' => $type->isCollection(),
        'keys' => array_map(dumpType(...), $type->getCollectionKeyTypes()),
        'values' => array_map(dumpType(...), $type->getCollectionValueTypes()),
    ];
}

function dumpValidators(array $validators): array
{
    return array_map(
        static fn(array $validator) => ['options' => dump($validator['options'])] + $validator,
        $validators
    );
}

function visibility(object $member): string
{
    return $member->isPublic() ? 'public' : ($member->isProtected() ? 'protected' : 'private');
}

function dumpProperty(Property $property): array
{
    $upload = $property->getFileUpload();
    return [
        'name' => $property->getName(),
        'visibility' => visibility($property),
        'types' => array_map(dumpType(...), $property->getTypes()),
        'primaryType' => $property->getPrimaryType() ? dumpType($property->getPrimaryType()) : null,
        'nullable' => $property->isNullable(),
        'objectStorage' => $property->isObjectStorageType(),
        'lazy' => $property->isLazy(),
        'transient' => $property->isTransient(),
        'cascade' => $property->getCascadeValue(),
        'validators' => dumpValidators($property->getValidators()),
        'fileUpload' => $upload === null ? null : [
            'validation' => dump($upload['validation']),
            'duplicationBehavior' => $upload['duplicationBehavior']->value,
        ] + $upload,
    ];
}

function dumpParameter(MethodParameter $parameter): array
{
    $definition = (new \ReflectionProperty($parameter, 'definition'))->getValue($parameter);
    return [
        'name' => $parameter->getName(),
        'type' => $parameter->getType(),
        'allowsNull' => $definition['allowsNull'],
        'optional' => $parameter->isOptional(),
        'hasDefaultValue' => $parameter->hasDefaultValue(),
        'defaultValue' => dump($parameter->getDefaultValue()),
        'ignoreValidation' => $parameter->ignoreValidation(),
        'validators' => dumpValidators($parameter->getValidators()),
    ];
}

function dumpSchema(string $className, bool $isController): array
{
    $schema = $GLOBALS['reflectionService']->getClassSchema($className);
    $methods = [];
    foreach ($schema->getMethods() as $name => $method) {
        // Of controllers only the actions are declared, the rest is wiring of the DI container.
        if ($isController && (!$method->isPublic() || !str_ends_with($name, 'Action'))) {
            continue;
        }
        $reflection = new \ReflectionMethod($className, $name);
        $rateLimit = ($reflection->getAttributes(RateLimit::class)[0] ?? null)?->newInstance();
        $methods[$name] = [
            'visibility' => visibility($method),
            'parameters' => array_values(array_map(dumpParameter(...), $method->getParameters())),
            'authorize' => array_map(static function (\ReflectionAttribute $attribute): array {
                $authorize = $attribute->newInstance();
                return [
                    'callback' => $authorize->callback,
                    'requireLogin' => $authorize->requireLogin,
                    'requireGroups' => $authorize->requireGroups,
                ];
            }, $reflection->getAttributes(Authorize::class)),
            'rateLimit' => $rateLimit === null ? null : get_object_vars($rateLimit),
        ];
    }
    ksort($methods);
    $ancestors = array_values(class_parents($className) + class_implements($className));
    sort($ancestors);
    return [
        'properties' => $isController ? [] : array_values(array_map(dumpProperty(...), $schema->getProperties())),
        'methods' => $methods,
        'ancestors' => $isController ? [] : $ancestors,
    ];
}

function argument(mixed $argument): mixed
{
    if (!is_array($argument)) {
        return $argument;
    }
    return match (array_key_first($argument)) {
        'ref' => $GLOBALS['variables'][$argument['ref']],
        'date' => new \DateTime('@' . $argument['date']),
        'enum' => constant($argument['enum']),
        default => array_map(argument(...), $argument),
    };
}

function step(array $step): mixed
{
    global $variables;
    [$operation, $name] = $step;
    switch ($operation) {
        case 'new':
            $variables[$name] = new $step[2](...array_map(argument(...), $step[3] ?? []));
            return null;
        case 'instantiate':
            $variables[$name] = (new \ReflectionClass($step[2]))->newInstanceWithoutConstructor();
            return null;
        case 'clone':
            $variables[$name] = clone $variables[$step[2]];
            return null;
        case 'proxy':
        case 'lazyStorage':
            [, , $parent, $property, $fieldValue, $related, $relation] = $step;
            $class = $operation === 'proxy' ? LazyLoadingProxy::class : LazyObjectStorage::class;
            $mapper = new FakeDataMapper(
                array_map(static fn(string $name) => $variables[$name], $related),
                constant(Relation::class . '::' . $relation)
            );
            $variables[$name] = new $class($variables[$parent], $property, $fieldValue, $mapper);
            return null;
        case 'call':
            $result = $variables[$name]->{$step[2]}(...array_map(argument(...), $step[3] ?? []));
            $dump = dump($result);
            if (isset($step[4])) {
                $variables[$step[4]] = $result;
            }
            return $dump;
        case 'string':
            return (string)$variables[$name];
        case 'json':
            return json_encode($variables[$name], JSON_THROW_ON_ERROR);
        case 'iterate':
            $items = [];
            foreach ($variables[$name] as $item) {
                $items[] = dump($item);
            }
            return $items;
        case 'count':
            return count($variables[$name]);
        case 'compare':
            return [$variables[$name] == $variables[$step[2]], $variables[$name] === $variables[$step[2]]];
        case 'path':
            return dump((new StandardVariableProvider($variables))->getByPath($name));
        case 'render':
            $view = new TemplateView();
            $view->getRenderingContext()->getTemplatePaths()->setTemplateSource($name);
            $view->assignMultiple($variables);
            return $view->render();
    }
    throw new \LogicException('Unknown step ' . $operation);
}

$models = [
    Model\Administrator::class,
    Model\Blog::class,
    Model\Category::class,
    Model\Comment::class,
    Model\DateExample::class,
    Model\DateTimeImmutableExample::class,
    Model\FrontendUserGroup::class,
    Model\Info::class,
    Model\NoTcaEntity::class,
    Model\Person::class,
    Model\Post::class,
    Model\RegistryEntry::class,
    Model\RestrictedComment::class,
    Model\Tag::class,
    Model\TtContent::class,
    Model\TtContentWithCType::class,
    Model\UntypedPropertyExample::class,
    ExtbaseModel\Category::class,
    ExtbaseModel\File::class,
    ExtbaseModel\FileReference::class,
    ExtbaseModel\Folder::class,
    ExtbaseOracle\Showcase::class,
    ExtbaseOracle\ExtendedShowcase::class,
];
$controllers = [
    Controller\BlogController::class,
    Controller\BlogPostEditingController::class,
    Controller\ContentController::class,
    ExtbaseOracle\ShowcaseController::class,
];

$fixture = ['models' => [], 'controllers' => [], 'enums' => [], 'scenarios' => []];
foreach ($models as $className) {
    $skeleton = (new \ReflectionClass($className))->newInstanceWithoutConstructor();
    $fixture['models'][$className] = dumpSchema($className, false) + [
        'constructed' => dump((new $className())->_getProperties(), false),
        'skeleton' => dump($skeleton->_getProperties(), false),
    ];
}
foreach ($controllers as $className) {
    $fixture['controllers'][$className] = dumpSchema($className, true);
}
foreach ([Model\Enum\Salutation::class, Model\Enum\AgeGroup::class, Model\Enum\ContentType::class] as $className) {
    $fixture['enums'][$className] = array_map(static fn(\BackedEnum $case) => [$case->name, $case->value], $className::cases());
}
foreach (glob($root . '/typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/blog_example/Classes/Domain/Repository/*.php') as $file) {
    $className = 'TYPO3Tests\\BlogExample\\Domain\\Repository\\' . basename($file, '.php');
    $fixture['repositories'][$className] = [
        'objectType' => ClassNamingUtility::translateRepositoryNameToModelName($className),
        'defaultOrderings' => dump((new \ReflectionClass($className))->getDefaultProperties()['defaultOrderings']),
    ];
}
$schema = $reflectionService->getClassSchema(Model\UntypedPropertyExample::class);
$dataMapper = (new \ReflectionClass(DataMapper::class))->newInstanceWithoutConstructor();
(new \ReflectionProperty(DataMapper::class, 'reflectionService'))->setValue($dataMapper, $reflectionService);
$lookups = [
    'property' => static fn() => $schema->getProperty('missing'),
    'method' => static fn() => $schema->getMethod('missing'),
    'childType' => static fn() => $dataMapper->getType(Model\UntypedPropertyExample::class, 'missing'),
    'untypedChildType' => static fn() => $dataMapper->getType(Model\UntypedPropertyExample::class, 'untyped'),
];
foreach ($lookups as $name => $lookup) {
    try {
        $lookup();
    } catch (\Exception $e) {
        $fixture['lookups'][$name] = [$e::class, $e->getCode(), $e->getMessage()];
    }
}
foreach (require __DIR__ . '/scenarios.php' as $scenario => $steps) {
    $variables = [];
    $results = [];
    foreach ($steps as $step) {
        $loads = [];
        try {
            $result = ['result' => step($step)];
        } catch (\Throwable $e) {
            $message = preg_replace(['/, called in .*$/', '/ in \S+ on line \d+/'], '', $e->getMessage());
            $result = ['exception' => [$e::class, $e->getCode(), $message]];
        }
        $results[] = ['step' => $step] + $result + ['loads' => $loads];
    }
    $fixture['scenarios'][$scenario] = $results;
}

file_put_contents(
    $argv[1],
    json_encode($fixture, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR) . "\n"
);
printf("%d models, %d scenarios\n", count($fixture['models']), count($fixture['scenarios']));
