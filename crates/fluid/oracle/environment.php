<?php

/*
 * The fixed environment every oracle case renders with: variables, objects, a resolver
 * that stubs TYPO3's own ViewHelpers and component collections.
 * tests/oracle.rs builds the same environment in Rust.
 */

use TYPO3Fluid\Fluid\Core\Component\AbstractComponentCollection;
use TYPO3Fluid\Fluid\Core\Parser\UnsafeHTMLString;
use TYPO3Fluid\Fluid\Core\ViewHelper\AbstractViewHelper;
use TYPO3Fluid\Fluid\Core\ViewHelper\ViewHelperInterface;
use TYPO3Fluid\Fluid\Core\ViewHelper\ViewHelperResolver;
use TYPO3Fluid\Fluid\View\TemplatePaths;

final class OracleUser
{
    public $name;
    public $email;
    public $tags = ['php', 'rust'];
    protected $level;
    private $active;
    private $children;

    public function __construct($name, $email, $level, $active, array $children = [])
    {
        $this->name = $name;
        $this->email = $email;
        $this->level = $level;
        $this->active = $active;
        $this->children = $children;
    }

    public function getName()
    {
        return $this->name;
    }

    public function getEmail()
    {
        return 'mailto:' . $this->email;
    }

    public function getLevel()
    {
        return $this->level;
    }

    public function isActive()
    {
        return $this->active;
    }

    public function hasChildren()
    {
        return $this->children !== [];
    }

    public function getChildren()
    {
        return $this->children;
    }
}

final class OracleStringable
{
    public $label = 'stringable';

    public function __toString(): string
    {
        return '<em>Stringable</em> & "text"';
    }
}

final class OraclePlain
{
    public $value = 'plain value';
    public $number = 7;
}

final class OracleBag implements ArrayAccess, Countable, IteratorAggregate
{
    public $data;

    public function __construct(array $data)
    {
        $this->data = $data;
    }

    public function offsetExists(mixed $offset): bool
    {
        return isset($this->data[$offset]);
    }

    public function offsetGet(mixed $offset): mixed
    {
        return $this->data[$offset] ?? null;
    }

    public function offsetSet(mixed $offset, mixed $value): void
    {
        $this->data[$offset] = $value;
    }

    public function offsetUnset(mixed $offset): void
    {
        unset($this->data[$offset]);
    }

    public function count(): int
    {
        return count($this->data);
    }

    public function getIterator(): Iterator
    {
        return new ArrayIterator($this->data);
    }
}

final class OracleIterator implements Iterator
{
    public $items = ['alpha' => 1, 'beta' => 2, 'gamma' => 3];
    private $position = 0;

    public function current(): mixed
    {
        return array_values($this->items)[$this->position];
    }

    public function key(): mixed
    {
        return array_keys($this->items)[$this->position];
    }

    public function next(): void
    {
        $this->position++;
    }

    public function rewind(): void
    {
        $this->position = 0;
    }

    public function valid(): bool
    {
        return $this->position < count($this->items);
    }

    public function getPosition()
    {
        return $this->position;
    }
}

function oracleVariables(): array
{
    $alice = new OracleUser('Alice', 'alice@example.com', 3, true);
    $bob = new OracleUser('Bob <Builder>', 'bob@example.com', 1, false, [$alice]);
    return [
        'text' => 'Hello World',
        'html' => '<b>bold</b> & "double" \'single\'',
        'empty' => '',
        'space' => '  padded  ',
        'zero' => 0,
        'one' => 1,
        'number' => 42,
        'negative' => -7,
        'float' => 4.56789,
        'floatWhole' => 2.0,
        'half' => 0.5,
        'yes' => true,
        'no' => false,
        'nothing' => null,
        'numericString' => '42',
        'floatString' => '1.5',
        'zeroString' => '0',
        'falseString' => 'false',
        'quoted' => '"quoted"',
        'multiline' => "line1\nline2\r\nline3",
        'unicode' => 'Grüße ÄÖÜ straße ǆ',
        'tags' => '<p>Para <a href="#">link</a></p><script>alert(1)</script>',
        'url' => 'https://example.com/a b?c=d&e=f',
        'list' => ['a', 'b', 'c'],
        'numbers' => [3, 1, 2, 10],
        'floats' => [1.5, 0.25, 2.0],
        'assoc' => ['first' => 'one', 'second' => 'two', 'third' => 'three'],
        'nested' => ['level1' => ['level2' => ['level3' => 'deep']], 'list' => [[1, 2], [3, 4]]],
        'mixed' => [1, '1', 1.0, true, null, 'a', [1]],
        'sparse' => [3 => 'c', 1 => 'a', 'x' => 'ex'],
        'emptyList' => [],
        'records' => [
            ['uid' => 1, 'title' => 'First', 'category' => 'news', 'price' => 9.5],
            ['uid' => 2, 'title' => 'Second', 'category' => 'blog', 'price' => 12],
            ['uid' => 3, 'title' => 'Third <3>', 'category' => 'news', 'price' => 0],
        ],
        'user' => $bob,
        'users' => [$alice, $bob],
        'stringable' => new OracleStringable(),
        'plain' => new OraclePlain(),
        'bag' => new OracleBag(['a' => 'A', 'b' => 'B', 'n' => null]),
        'iterator' => new OracleIterator(),
        'safe' => new UnsafeHTMLString('<strong>safe</strong>'),
        'settings' => ['layout' => 'Default', 'color' => 'red', 'items' => ['x' => 1]],
        'key' => 'first',
        'path' => 'level1.level2',
        'big' => PHP_INT_MAX,
        'separator' => ', ',
        'format' => '%s has %d items',
        'json' => '{"a":1}',
        'csv' => 'a, b ,c',
        'template' => 'Hello {text}',
        'partialName' => 'Card',
        'sectionName' => 'Main',
    ];
}

/** A short, deterministic rendering of any value for stub output. */
function oracleDump(mixed $value): string
{
    return match (true) {
        $value === null => 'null',
        is_bool($value) => $value ? 'true' : 'false',
        is_array($value) => '[' . implode(',', array_map(
            static fn ($key) => $key . ':' . oracleDump($value[$key]),
            array_keys($value)
        )) . ']',
        is_object($value) => get_class($value),
        default => (string)$value,
    };
}

/** Stands in for every TYPO3 ViewHelper: prints its name, arguments and children. */
final class OracleStubViewHelper extends AbstractViewHelper
{
    protected $escapeOutput = false;
    private array $additional = [];

    public function validateAdditionalArguments(array $arguments): void {}

    public function handleAdditionalArguments(array $arguments): void
    {
        $this->additional = $arguments;
    }

    public function render(): string
    {
        $name = $this->viewHelperNode->getNamespace() . ':' . $this->viewHelperNode->getName();
        $output = '[' . $name;
        foreach ($this->additional as $key => $value) {
            $output .= ' ' . $key . '=' . oracleDump($value);
        }
        return $output . ']' . oracleDump($this->renderChildren()) . '[/' . $name . ']';
    }
}

/** TYPO3's ViewHelper classes, which the stub replaces, by class name. */
function oracleStubClasses(string $root): array
{
    $classes = [];
    foreach (glob($root . '/typo3/sysext/*/Classes/ViewHelpers') as $directory) {
        $files = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($directory, FilesystemIterator::SKIP_DOTS));
        foreach ($files as $file) {
            if (!str_ends_with($file->getFilename(), 'ViewHelper.php')) {
                continue;
            }
            $source = file_get_contents($file->getPathname());
            if (preg_match('/^namespace ([^;]+);/m', $source, $namespace)
                && preg_match('/^(?:final |abstract |readonly )*class (\w+)/m', $source, $class)
            ) {
                $classes[] = $namespace[1] . '\\' . $class[1];
            }
        }
    }
    sort($classes);
    return $classes;
}

final class OracleViewHelperResolver extends ViewHelperResolver
{
    public function createViewHelperInstanceFromClassName(string $viewHelperClassName): ViewHelperInterface
    {
        if (str_starts_with($viewHelperClassName, 'TYPO3\\CMS\\')) {
            return new OracleStubViewHelper();
        }
        return parent::createViewHelperInstanceFromClassName($viewHelperClassName);
    }
}

final class OracleComponents extends AbstractComponentCollection
{
    public function getTemplatePaths(): TemplatePaths
    {
        $paths = new TemplatePaths();
        $paths->setTemplateRootPaths([__DIR__ . '/Fixtures/Components/']);
        return $paths;
    }
}

final class OracleOpenComponents extends AbstractComponentCollection
{
    public function getTemplatePaths(): TemplatePaths
    {
        $paths = new TemplatePaths();
        $paths->setTemplateRootPaths([__DIR__ . '/Fixtures/Components/']);
        return $paths;
    }

    public function getAdditionalVariables(string $viewHelperName): array
    {
        return ['collection' => 'open', 'component' => $viewHelperName];
    }

    protected function additionalArgumentsAllowed(string $viewHelperName): bool
    {
        return true;
    }
}
