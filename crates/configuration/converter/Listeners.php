<?php

declare(strict_types=1);

namespace TYPO3\RustConverter;

use PhpParser\ConstExprEvaluator;
use PhpParser\Node;
use PhpParser\Node\Expr;
use PhpParser\Node\Stmt;
use PhpParser\NodeFinder;
use PhpParser\NodeTraverser;
use PhpParser\NodeVisitor\NameResolver;
use PhpParser\ParserFactory;
use Symfony\Component\DependencyInjection\Attribute\Autoconfigure;
use Symfony\Component\DependencyInjection\Attribute\AutoconfigureTag;
use Symfony\Component\Yaml\Tag\TaggedValue;
use Symfony\Component\Yaml\Yaml;
use TYPO3\CMS\Core\Attribute\AsEventListener;

/**
 * Finds the event listeners of an extension, as `ListenerProviderPass` collects them: from
 * `#[AsEventListener]`, the attributes of Symfony for tags, and `Configuration/Services.yaml`. Listeners that
 * PHP code registers, such as `Services.php`, are not found.
 */
final class Listeners
{
    /** @var list<array{event: string, class: string, method: string, before: string, after: string}> */
    public array $listeners = [];

    /** @var string[] */
    public array $notes = [];

    /** @var array<string, Stmt\Class_> */
    private array $classes = [];

    /**
     * @param string[] $directories The directories with classes of the extension
     */
    public function __construct(private readonly string $extension, array $directories)
    {
        foreach ($directories as $directory) {
            if (is_dir($directory)) {
                $this->parseClasses($directory);
            }
        }
        foreach ($this->classes as $name => $class) {
            if (!$class->isAbstract()) {
                $this->addAttributes($name, $class);
            }
        }
        $services = $extension . '/Configuration/Services.yaml';
        if (is_file($services)) {
            $this->addServices((string)file_get_contents($services));
        } elseif ($this->listeners !== []) {
            $this->notes[] = 'Configuration/Services.yaml does not exist: TYPO3 only uses #[AsEventListener] of classes that are services.';
        }
        usort($this->listeners, static fn(array $a, array $b): int => $a <=> $b);
        $this->listeners = array_values(array_unique($this->listeners, SORT_REGULAR));
    }

    private function parseClasses(string $directory): void
    {
        $files = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS));
        foreach ($files as $file) {
            if ($file->getExtension() !== 'php') {
                continue;
            }
            try {
                $statements = (new ParserFactory())->createForNewestSupportedVersion()->parse((string)file_get_contents($file->getPathname())) ?? [];
            } catch (\PhpParser\Error $error) {
                $this->notes[] = $this->relative($file->getPathname()) . ': not checked for event listeners: ' . $error->getMessage();
                continue;
            }
            $statements = (new NodeTraverser(new NameResolver()))->traverse($statements);
            foreach ((new NodeFinder())->findInstanceOf($statements, Stmt\Class_::class) as $class) {
                if (isset($class->namespacedName)) {
                    // The code of the methods would only need memory
                    $class->stmts = $class->getMethods();
                    foreach ($class->stmts as $method) {
                        $method->stmts = null;
                    }
                    $class->setAttribute('file', $this->relative($file->getPathname()));
                    $this->classes[$class->namespacedName->toString()] = $class;
                }
            }
        }
    }

    private function relative(string $path): string
    {
        return str_starts_with($path, $this->extension . '/') ? substr($path, strlen($this->extension) + 1) : $path;
    }

    private function addAttributes(string $name, Stmt\Class_ $class): void
    {
        foreach ([$class, ...$class->getMethods()] as $node) {
            foreach ($node->attrGroups as $group) {
                foreach ($group->attrs as $attribute) {
                    try {
                        foreach ($this->tags($attribute) as $tag) {
                            if ($node instanceof Stmt\ClassMethod) {
                                $tag['method'] ??= $node->name->toString();
                            }
                            $this->add($name, $tag);
                        }
                    } catch (\Throwable $exception) {
                        $this->notes[] = $class->getAttribute('file') . ':' . $attribute->getStartLine() . ': an event listener that is not in the list: ' . $exception->getMessage();
                    }
                }
            }
        }
    }

    /**
     * The tags "event.listener" an attribute adds.
     *
     * @return list<array<string, mixed>>
     */
    private function tags(Node\Attribute $attribute): array
    {
        $name = $attribute->name->toString();
        if ($name === AsEventListener::class) {
            return [$this->arguments($attribute, ['identifier', 'event', 'method', 'before', 'after'])];
        }
        if ($name === AutoconfigureTag::class) {
            $arguments = $this->arguments($attribute, ['name', 'attributes']);
            return ($arguments['name'] ?? null) === AsEventListener::TAG_NAME ? [$arguments['attributes'] ?? []] : [];
        }
        if ($name === Autoconfigure::class) {
            // Other arguments, such as calls, do not matter
            $attribute->args = array_filter($attribute->args, static fn(Node\Arg $argument): bool => $argument->name === null || $argument->name->toString() === 'tags');
            return $this->listenerTags($this->arguments($attribute, ['tags'])['tags'] ?? []);
        }
        return [];
    }

    /**
     * @return list<array<string, mixed>> The attributes of the tags "event.listener"
     */
    private function listenerTags(array $tags): array
    {
        $result = [];
        foreach ($tags as $tag) {
            if (!is_array($tag)) {
                $tag = ['name' => $tag];
            } elseif (count($tag) === 1 && is_array(current($tag))) {
                // The short form "- event.listener: {event: …}"
                $tag = ['name' => key($tag)] + current($tag);
            }
            if (($tag['name'] ?? null) === AsEventListener::TAG_NAME) {
                $result[] = $tag;
            }
        }
        return $result;
    }

    /**
     * @param string[] $names
     * @return array<string, mixed>
     */
    private function arguments(Node\Attribute $attribute, array $names): array
    {
        $evaluator = new ConstExprEvaluator(static function (Expr $expression): mixed {
            if ($expression instanceof Expr\ClassConstFetch && $expression->class instanceof Node\Name && $expression->name instanceof Node\Identifier) {
                $class = $expression->class->toString();
                return strtolower($expression->name->toString()) === 'class' ? $class : constant($class . '::' . $expression->name->toString());
            }
            throw new \RuntimeException('the arguments are only known in PHP');
        });
        $result = [];
        foreach ($attribute->args as $index => $argument) {
            $result[$argument->name?->toString() ?? $names[$index]] = $evaluator->evaluateDirectly($argument->value);
        }
        return array_filter($result, static fn(mixed $value): bool => $value !== null);
    }

    private function addServices(string $source): void
    {
        try {
            $services = Yaml::parse($source, Yaml::PARSE_CUSTOM_TAGS | Yaml::PARSE_CONSTANT)['services'] ?? [];
        } catch (\Throwable $exception) {
            $this->notes[] = 'Configuration/Services.yaml: not checked for event listeners: ' . $exception->getMessage();
            return;
        }
        foreach ($services as $name => $service) {
            $tags = is_array($service) ? $service['tags'] ?? [] : [];
            if ($tags instanceof TaggedValue || !is_array($tags)) {
                $tags = [$tags];
            }
            foreach ($this->listenerTags($tags) as $tag) {
                try {
                    if ($name === '_defaults' || $name === '_instanceof') {
                        throw new \RuntimeException('the tag is for all services');
                    }
                    $this->add(ltrim((string)($service['class'] ?? $name), '\\'), $tag);
                } catch (\Throwable $exception) {
                    $this->notes[] = 'Configuration/Services.yaml, ' . $name . ': an event listener that is not in the list: ' . $exception->getMessage();
                }
            }
        }
        foreach ($services['_instanceof'] ?? [] as $name => $service) {
            if (str_contains((string)json_encode($service['tags'] ?? []), AsEventListener::TAG_NAME)) {
                $this->notes[] = 'Configuration/Services.yaml, _instanceof ' . $name . ': event listeners that are not in the list.';
            }
        }
    }

    private function add(string $class, array $tag): void
    {
        $events = (array)($tag['event'] ?? $this->parameterTypes($class, $tag['method'] ?? '__invoke'));
        foreach ($events as $event) {
            $this->listeners[] = [
                'event' => ltrim((string)$event, '\\'),
                'class' => $class,
                'method' => (string)($tag['method'] ?? '__invoke'),
                'before' => (string)($tag['before'] ?? ''),
                'after' => (string)($tag['after'] ?? ''),
            ];
        }
    }

    /**
     * The types of the first parameter, which name the events.
     *
     * @return string[]
     */
    private function parameterTypes(string $class, string $method): array
    {
        $type = ($this->classes[$class] ?? null)?->getMethod($method)?->params[0]->type ?? null;
        $types = $type instanceof Node\UnionType ? $type->types : [$type];
        $names = [];
        foreach ($types as $type) {
            if ($type instanceof Node\Name) {
                $names[] = $type->toString();
            }
        }
        if ($names !== []) {
            return $names;
        }
        // The method may come from a parent class or a trait
        if (method_exists($class, $method)) {
            $type = ((new \ReflectionMethod($class, $method))->getParameters()[0] ?? null)?->getType();
            $types = $type instanceof \ReflectionUnionType ? $type->getTypes() : [$type];
            foreach ($types as $type) {
                if ($type instanceof \ReflectionNamedType && !$type->isBuiltin()) {
                    $names[] = $type->getName();
                }
            }
        }
        return $names !== [] ? $names : throw new \RuntimeException('no event for ' . $class . '::' . $method);
    }
}
