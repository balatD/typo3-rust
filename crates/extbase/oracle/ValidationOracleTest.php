<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Extbase;

use PHPUnit\Framework\Attributes\Test;
use Symfony\Component\Validator\Constraint;
use Symfony\Component\Validator\Constraints as Assert;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Http\UploadedFile;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;
use TYPO3\CMS\Extbase\Reflection\ReflectionService;
use TYPO3\CMS\Extbase\Validation\Validator\AbstractCompositeValidator;
use TYPO3\CMS\Extbase\Validation\Validator\AbstractGenericObjectValidator;
use TYPO3\CMS\Extbase\Validation\Validator\ConstraintDecoratingValidator;
use TYPO3\CMS\Extbase\Validation\Validator\ValidatorInterface;
use TYPO3\CMS\Extbase\Validation\ValidatorResolver;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;
use TYPO3Rust\ExtbaseOracle as Own;
use TYPO3Rust\ExtbaseOracle\OracleValues;
use TYPO3Tests\TestValidators\Domain\Model as TestModel;

require_once __DIR__ . '/OracleValues.php';
require_once __DIR__ . '/ValidationFixtures.php';

/**
 * Records for the Rust port the results of Extbase's validators with their messages: the simple
 * ones, those of uploaded files, conjunctions, disjunctions and collections, the validators the
 * ValidatorResolver collects for models and constraints of symfony/validator.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/ValidationOracleTest.php
 */
final class ValidationOracleTest extends FunctionalTestCase
{
    private const LABEL = 'LLL:EXT:test_validators/Resources/Private/Language/locallang.xlf:validator.translateerrormessagewithoutextensionname.custom_message';
    private const UPLOADS = 'typo3/sysext/extbase/Tests/Functional/Mvc/Controller/Fixture/Uploads/';
    private const NAMESPACE = 'TYPO3\\CMS\\Extbase\\Validation\\Validator\\';

    protected bool $initializeDatabase = false;

    protected array $testExtensionsToLoad = [
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/test_validators',
    ];

    /** @var array<int, int> positions of the objects of storages by object id */
    private array $positions = [];

    #[Test]
    public function record(): void
    {
        $GLOBALS['TYPO3_REQUEST'] = (new ServerRequest('https://example.com/'))
            ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE);
        $fixture = [
            'environment' => $this->environment(),
            'simple' => [],
            'uploads' => [],
            'composites' => [],
            'resolver' => [],
            'objects' => [],
            'constraints' => [],
        ];
        foreach ($this->simpleCases() as [$validator, $options, $values]) {
            $results = [];
            foreach ($values as $value) {
                $results[] = [
                    'value' => is_object($value) ? $value::class : OracleValues::dump($value),
                    ...$this->validate(fn() => $this->create($validator, $options), $value),
                ];
            }
            $fixture['simple'][] = ['validator' => $validator, 'options' => OracleValues::dump($options), 'results' => $results];
        }
        foreach ($this->uploadCases() as [$validator, $options, $files]) {
            $fixture['uploads'][] = [
                'validator' => $validator,
                'options' => OracleValues::dump($options),
                'files' => $files,
                ...$this->validate(fn() => $this->create($validator, $options), $this->files($files)),
            ];
        }
        foreach ($this->compositeCases() as [$validator, $children, $value]) {
            $fixture['composites'][] = [
                'validator' => $validator,
                'children' => array_map(static fn(array $child) => [$child[0], OracleValues::dump($child[1])], $children),
                'value' => OracleValues::dump($value),
                ...$this->validate(function () use ($validator, $children): ValidatorInterface {
                    $composite = $this->create($validator, []);
                    foreach ($children as $child) {
                        $composite->addValidator($this->create(...$child));
                    }
                    return $composite;
                }, $value),
            ];
        }
        foreach ($this->models() as $class) {
            $fixture['resolver'][$class] = $this->resolve($class);
        }
        foreach ($this->graphs() as $name => $objects) {
            $resolver = $this->get(ValidatorResolver::class);
            (new \ReflectionProperty($resolver, 'baseValidatorConjunctions'))->setValue($resolver, []);
            foreach ($objects as $object) {
                $class = $object::class;
                $fixture['objects'][$name][] = $this->validate(static fn() => $resolver->getBaseValidatorConjunction($class), $object);
            }
        }
        foreach ($this->constraintCases() as [$name, $arguments, $value]) {
            /** @var Constraint $constraint */
            $constraint = new $name(...$arguments);
            $fixture['constraints'][] = [
                'constraint' => substr($name, (int)strrpos($name, '\\') + 1),
                'arguments' => $arguments,
                'value' => $value,
                ...$this->validate(static fn() => new ConstraintDecoratingValidator($constraint), $value),
            ];
        }
        $json = str_replace([Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')], ['/instance', '/repository'], OracleValues::lines($fixture));
        file_put_contents(__DIR__ . '/../tests/fixtures/validation.json', $json);
        self::assertNotEmpty($fixture['simple']);
    }

    private function create(string $validator, array $options): ValidatorInterface
    {
        return $this->get(ValidatorResolver::class)->createValidator($validator, $options);
    }

    private function validate(callable $create, mixed $value): array
    {
        try {
            $errors = OracleValues::result($create()->validate($value));
            foreach ($errors as &$error) {
                $error[0] = preg_replace_callback('/\d+/', fn(array $match) => (string)($this->positions[(int)$match[0]] ?? $match[0]), $error[0]);
            }
            return ['errors' => $errors];
        } catch (\Throwable $e) {
            return OracleValues::exception($e);
        }
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        return [
            'packages' => $packages,
            'confVars' => [
                'SYS' => array_intersect_key($GLOBALS['TYPO3_CONF_VARS']['SYS'], array_flip(['encryptionKey', 'textfile_ext', 'mediafile_ext', 'miscfile_ext', 'FileInfo'])),
            ],
        ];
    }

    private function simpleCases(): array
    {
        $empty = [null, ''];
        $others = [0, 1, -5, 1.5, 2.0, true, false, [], ['x'], new \DateTime('@0'), new \DateTimeImmutable('@0'), new Own\Leaf(), new \stdClass()];
        $texts = ['a', 'abc', 'äöü', 'abc123', 'a b', "abc\n", "\xff\xfe", '0', '1', ' 1', '1 ', '01', '-0', '+5', '1.5', '1e3', '.5', '5.', '1.2.3', '-', '9223372036854775807', '9223372036854775808', '-9223372036854775808', 'true', '<b>x</b>', '<foo', 'a < b', 'foo/>bar', "foo\0bar", '<!-- x -->', '1,5', "1\n", '0x1A'];
        $all = [...$empty, ...$texts, ...$others];
        $custom = ['message' => 'Plain message'];
        $cases = [];
        foreach (['Alphanumeric', 'Float', 'Integer', 'Number', 'String', 'Text', 'DateTime', 'NotEmpty', 'NumberRange', 'StringLength', 'Boolean', 'EmailAddress', 'Url'] as $validator) {
            $cases[] = [$validator, [], $all];
        }
        foreach (['int', 'numeric', 'double', 'bool', self::NAMESPACE . 'IntegerValidator', '\\' . self::NAMESPACE . 'IntegerValidator'] as $validator) {
            $cases[] = [$validator, [], ['x', '5', '5.5']];
        }
        foreach (['Alphanumeric', 'Float', 'Integer', 'Number', 'String', 'Text', 'DateTime', 'EmailAddress', 'Url'] as $validator) {
            foreach (['Plain message', self::LABEL, 'test_validators.messages:validator.translateerrormessagewithoutextensionname.custom_message', 'unknown_package.messages:some.key', 'test_validators.messages:missing.key', 'With %s and 100%'] as $message) {
                $cases[] = [$validator, ['message' => $message], [['x'], '<b>']];
            }
            $cases[] = [$validator, ['message' => 'x', 'other' => 1, 'more' => 2], ['x']];
        }
        foreach ([true, false, 1, 0, '1', '0', 'true', 'TRUE', 'false', '', 'yes', null] as $is) {
            $cases[] = ['Boolean', ['is' => $is], [...$empty, true, false, 1, 0, 'true', '1', '0', []]];
        }
        $cases[] = ['Boolean', ['is' => true, 'notTrueMessage' => 'not true', 'notFalseMessage' => 'not false'], [true, false, 'x']];
        $cases[] = ['Boolean', ['is' => false, 'notTrueMessage' => 'not true', 'notFalseMessage' => 'not false'], [true, false, 'x']];
        $cases[] = ['NotEmpty', ['nullMessage' => 'null', 'emptyMessage' => 'empty'], [null, '', [], new ObjectStorage(), 0, '0', false]];
        $cases[] = ['NotEmpty', $custom, ['']];
        foreach ([['minimum' => 1, 'maximum' => 3], ['minimum' => 3, 'maximum' => 1], ['minimum' => 2], ['maximum' => 2], ['minimum' => 1.5, 'maximum' => '2.5'], ['minimum' => 1, 'maximum' => 3, 'notValidMessage' => 'invalid', 'notInRangeMessage' => 'range %d-%d']] as $options) {
            $cases[] = ['NumberRange', $options, ['', 'x', '0', '1', 1, 2, '2.5', 3, '3', 4, 1.5, '1.4999', ' 2', []]];
        }
        foreach ([['minimum' => 2, 'maximum' => 4], ['minimum' => 2], ['maximum' => 2], ['minimum' => 4, 'maximum' => 2], ['maximum' => 0], ['minimum' => 2, 'maximum' => 4, 'betweenMessage' => 'between'], ['minimum' => 2, 'lessMessage' => 'less'], ['maximum' => 2, 'exceedMessage' => 'exceed'], ['minimum' => '2', 'maximum' => '4']] as $options) {
            $cases[] = ['StringLength', $options, ['', 'a', 'ab', 'äöü', 'äöüß', 'abcde', "\xff\xff\xff", 5, new Own\Leaf(), new \stdClass()]];
        }
        foreach ([['regularExpression' => '/^simple[0-9]expression$/'], ['regularExpression' => '/^\pL+$/u'], ['regularExpression' => '/^simple[0-9]expression$'], ['regularExpression' => '/^x$/', 'message' => 'no x'], ['regularExpression' => ''], []] as $options) {
            $cases[] = ['RegularExpression', $options, [null, '', 'simple1expression', 'simple1expressions', 'äöü', "x\n", 'y', "\xff", 5, ['x']]];
        }
        $cases[] = ['EmailAddress', [], [
            'andreas.foerthner@netlogix.de', 'user@localhost', 'user@localhost.localdomain', 'info@guggenheim.museum', 'just@test.invalid', 'just+spam@test.de', 'foo@bar.com, bar@foo.com',
            'andreas.foerthner@', '@typo3.org', 'someone@typo3.', 'local@192.168.2', 'local@192.168.270.1', 'foo@bar.com' . chr(0), 'foo@bar.org' . chr(10), 'andreas@foerthner@example.com',
            'some@one.net ', 'two..dots@example.com', '.dot@example.com', 'dot.@example.com', '"quoted"@example.com', '"quoted space"@example.com', 'a b@example.com', 'a@exam ple.com', 'a@-example.com', 'a@example-.com', 'a@exa_mple.com',
            'a@[127.0.0.1]', 'a@[nonsense]', 'ü@example.com', 'a@exämple.com', 'a@example.com (comment)', 'email @example.com', 'a@example..com', "a@example.com\r\nBcc: b@example.com", str_repeat('a', 65) . '@example.com', 'a@' . str_repeat('b', 64) . '.com', "a'b@example.com", 'a<b@example.com', 'a@b@c.de', 'a,b@example.com', 'a;b@example.com', 'a:b@example.com', '<a@example.com>', 'a\\@example.com', '"a\\"b"@example.com', '"a"b@example.com', 'a@example.com.', 'a@123.com', 'a@1',
        ]];
        $cases[] = ['Url', [], [
            'https://typo3.org/', 'https://testify.typo3.org/', 'https://testify.typo3.org/testify', 'mailto:foobar@example.com', 'mailto:foobar@example.com?subject=Unit+test+results', 'ftp://remotestorage.org', 'tel:01189998819991197253', 'monk://convert.wololo',
            'typo3.org', 'testify', 'javascript:alert(1)', 'data:text/html,x', 'http://', 'http://a b', 'http://a/ b', 'http://a/ü', '//example.com', 'http://user:pw@example.com:80/x?y#z', 'http://example.com:99999', 'http://ex_ample.com', 'http://-a.com', "http://a.com\n", 'file:///etc/passwd', 'http:/a.com', 'HTTP://A.COM',
        ]];
        foreach ([TestValidator('CustomValidator'), TestValidator('TranslateErrorMessageWithExtensionNameValidator'), TestValidator('TranslateErrorMessageWithoutExtensionNameValidator')] as $validator) {
            $cases[] = [$validator, [], [null, 'value']];
        }
        $cases[] = [TestValidator('CustomValidator'), ['foo' => 'bar'], ['value']];
        $cases[] = [TestValidator('CustomValidator'), ['bar' => 'foo'], ['value']];
        $cases[] = [TestValidator('TranslateErrorMessageWithoutExtensionNameValidator'), $custom, ['value']];
        $cases[] = ['Collection', [], [...$empty, [], ['x'], new ObjectStorage(), new \stdClass()]];
        $cases[] = ['Collection', ['elementValidator' => 'EmailAddress'], [['foo@bar.de', 'not valid', 'a' => 'also not', 'x.y' => 'dot']]];
        $cases[] = ['Collection', ['elementType' => 'string'], [['x']]];
        $cases[] = ['Collection', ['elementType' => Own\Node::class], [['x'], new \stdClass()]];
        $cases[] = ['Collection', ['other' => 'x'], [[]]];
        $cases[] = ['GenericObject', [], [...$empty, 'x', 5, 1.5, true, [], new \stdClass(), new Own\Leaf()]];
        $cases[] = ['GenericObject', ['x' => 1], ['x']];
        $cases[] = ['Conjunction', ['x' => 1], ['x']];
        $cases[] = ['Disjunction', ['x' => 1], ['x']];
        foreach (['FileName', 'FileExtension', 'FileSize', 'MimeType', 'ImageDimensions', 'FileExtensionMimeTypeConsistency'] as $validator) {
            $options = $validator === 'MimeType' ? ['allowedMimeTypes' => ['image/jpeg']] : [];
            $cases[] = [$validator, $options, [...$empty, 'file.txt', 5, new \stdClass(), new ObjectStorage()]];
        }
        return $cases;
    }

    private function uploadCases(): array
    {
        $names = ['test.jpg', 'test.txt', 'test.exe', 'test.php', 'test.pdf', 'test.webp', 'test.html', 'test.xml', 'test-is-exe.txt', 'test-is-jpg.exe', 'test-is-jpg.txt', 'test-is-pdf.txt', 'test-is-webp.jpg'];
        $files = array_map(static fn(string $name) => [[$name, $name]], $names);
        $cases = [];
        foreach ($files as $file) {
            $cases[] = ['FileExtensionMimeTypeConsistency', [], $file];
            $cases[] = ['FileName', [], $file];
            foreach ([['image/jpeg'], ['image/jpeg', 'text/plain', 'application/pdf'], ['text/plain', 'text/html', 'text/xml']] as $types) {
                $cases[] = ['MimeType', ['allowedMimeTypes' => $types], $file];
                $cases[] = ['MimeType', ['allowedMimeTypes' => $types, 'ignoreFileExtensionCheck' => true], $file];
            }
            $cases[] = ['FileExtension', ['useStorageDefaults' => true], $file];
            $cases[] = ['FileExtension', ['allowedFileExtensions' => ['exe'], 'useStorageDefaults' => true], $file];
        }
        foreach (['a.php', 'a.PHP', 'a.phar', 'a.php5', 'a.phtml', 'a.php.txt', '.htaccess', 'a.htaccess', "a\0.txt", "a\n.txt", 'a.txt', '', 'php', 'a.pht', 'a.shtml', 'a.module', 'a.php ', 'a.jpg.php'] as $name) {
            $cases[] = ['FileName', [], [['test.txt', $name]]];
        }
        foreach (['photo.jpg', 'photo.JPG', 'photo.Jpg', 'photo.jpeg', 'photo', 'photo.', '.jpg', 'a.jpg.txt', 'a.txt.jpg', 'a.jpg ', 'ä.JPG'] as $name) {
            $cases[] = ['FileExtension', ['allowedFileExtensions' => ['jpg']], [['test.jpg', $name]]];
            $cases[] = ['FileExtension', ['allowedFileExtensions' => ['JPG', 'png'], 'notAllowedMessage' => 'no %s'], [['test.jpg', $name]]];
            $cases[] = ['FileExtensionMimeTypeConsistency', ['notAllowedMessage' => 'ignored'], [['test.jpg', $name]]];
            $cases[] = ['FileExtensionMimeTypeConsistency', [], [['test.txt', $name]]];
        }
        foreach ([[], ['allowedFileExtensions' => []], ['allowedFileExtensions' => 'jpg'], ['useStorageDefaults' => false], ['useStorageDefaults' => true, 'allowedFileExtensions' => []]] as $options) {
            $cases[] = ['FileExtension', $options, [['test.jpg', 'a.jpg']]];
        }
        foreach ([[], ['allowedMimeTypes' => []], ['allowedMimeTypes' => ''], ['allowedMimeTypes' => 'image/jpeg'], ['allowedMimeTypes' => ['image/png'], 'notAllowedMessage' => 'not %s', 'invalidExtensionMessage' => 'x'], ['allowedMimeTypes' => ['image/jpeg'], 'invalidExtensionMessage' => 'extension %s']] as $options) {
            $cases[] = ['MimeType', $options, [['test.jpg', 'a.jpg']]];
            $cases[] = ['MimeType', $options, [['test.jpg', 'a.txt']]];
        }
        foreach ([[], ['minimum' => '1K'], ['minimum' => '876B'], ['minimum' => '877B'], ['maximum' => '875B'], ['maximum' => '876B'], ['maximum' => '1K'], ['maximum' => '0.5K'], ['maximum' => '.5k'], ['minimum' => '1M'], ['minimum' => '1.5G'], ['minimum' => '10K', 'maximum' => '1K'], ['minimum' => 'x'], ['maximum' => 'x'], ['maximum' => '10'], ['maximum' => '10T'], ['maximum' => '-1K'], ['maximum' => "1K\n"], ['maximum' => '1B', 'exceedMessage' => 'max'], ['minimum' => '1M', 'lessMessage' => 'min'], ['maximum' => '500B', 'byteSizeUnits' => ' <B>| "K"'], ['minimum' => '30K', 'byteSizeUnits' => 'iec'], ['minimum' => '1100B'], ['minimum' => '922B'], ['minimum' => '20480B']] as $options) {
            $cases[] = ['FileSize', $options, [['test.jpg', 'a.jpg']]];
        }
        foreach ([[], ['width' => 10], ['height' => 9999], ['width' => 9999, 'height' => 9999], ['minWidth' => 1000], ['minHeight' => 1000], ['maxWidth' => 1], ['maxHeight' => 1], ['minWidth' => 2, 'maxWidth' => 1], ['minHeight' => 2, 'maxHeight' => 1], ['maxWidth' => 1, 'maxHeight' => 1, 'maxWidthMessage' => 'w %d', 'maxHeightMessage' => 'h %d'], ['width' => '1', 'minWidth' => '1'], ['minWidth' => 1, 'minHeight' => 1, 'maxWidth' => 5000, 'maxHeight' => 5000]] as $options) {
            $cases[] = ['ImageDimensions', $options, [['test.jpg', 'a.jpg']]];
            $cases[] = ['ImageDimensions', $options, [['test.webp', 'a.webp'], ['test.jpg', 'a.jpg']]];
        }
        $cases[] = ['ImageDimensions', ['maxWidth' => 1], [['logo', 'logo.svg']]];
        // Several files
        $several = [['test.jpg', 'a.jpg'], ['test.pdf', 'b.php'], ['test-is-jpg.txt', 'c.txt'], ['test.jpg', 'd.jpg']];
        $cases[] = ['FileName', [], $several];
        $cases[] = ['FileExtension', ['allowedFileExtensions' => ['jpg']], $several];
        $cases[] = ['FileExtensionMimeTypeConsistency', [], $several];
        $cases[] = ['FileSize', ['maximum' => '1K'], $several];
        // Without the PDF, whose size ImageMagick finds out where it is installed
        $cases[] = ['ImageDimensions', ['maxWidth' => 1], [$several[0], ['test.txt', 'b.txt'], $several[3]]];
        $cases[] = ['MimeType', ['allowedMimeTypes' => ['image/jpeg']], $several];
        $cases[] = ['MimeType', ['allowedMimeTypes' => ['image/jpeg']], [['test-is-jpg.txt', 'c.txt'], ['test-is-jpg.txt', 'd.txt']]];
        $cases[] = ['ImageDimensions', ['minWidth' => 1, 'minHeight' => 1], [['test.txt', 'a.txt']]];
        foreach (['FileName', 'FileSize', 'FileExtensionMimeTypeConsistency'] as $validator) {
            $cases[] = [$validator, [], [['test.jpg', 'a.jpg'], ['object', '']]];
        }
        $cases[] = ['FileSize', [], []];
        $cases[] = ['FileSize', ['minimum' => 'x'], []];
        return $cases;
    }

    private function files(array $files): UploadedFile|ObjectStorage
    {
        $directory = Environment::getProjectPath() . '/uploads';
        GeneralUtility::rmdir($directory, true);
        mkdir($directory);
        $uploaded = [];
        foreach ($files as $index => [$source, $name]) {
            if ($source === 'object') {
                $uploaded[] = new Own\Leaf();
                continue;
            }
            $path = $directory . '/' . $index;
            $source === 'logo'
                ? file_put_contents($path, '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"></svg>')
                : copy(ORIGINAL_ROOT . self::UPLOADS . $source, $path);
            $uploaded[] = new UploadedFile($path, 100, UPLOAD_ERR_OK, $name);
        }
        if (count($uploaded) === 1) {
            return $uploaded[0];
        }
        $storage = new ObjectStorage();
        array_map($storage->attach(...), $uploaded);
        return $storage;
    }

    private function compositeCases(): array
    {
        $email = ['EmailAddress', []];
        $short = ['StringLength', ['maximum' => 5]];
        $integer = ['Integer', []];
        $never = ['NotEmpty', []];
        $cases = [];
        foreach (['Conjunction', 'Disjunction'] as $composite) {
            foreach ([[], [$email], [$email, $short], [$short, $email], [$email, $short, $integer], [$integer, $email], [$never, $email]] as $children) {
                foreach ([null, '', '5', 'long text', 'a@b.de', 'long@example.com'] as $value) {
                    $cases[] = [$composite, $children, $value];
                }
            }
        }
        return $cases;
    }

    private function models(): array
    {
        return [
            'string', 'int', \DateTime::class,
            TestModel\Model::class, TestModel\AnotherModel::class, TestModel\AliasedModel::class, TestModel\ModelWithTransientProperty::class,
            Own\Node::class, Own\Leaf::class, Own\WithoutGetter::class, Own\WithoutType::class, Own\WrongOption::class, Own\UnknownValidator::class, Own\Constrained::class,
        ];
    }

    private function resolve(string $class): array
    {
        $resolver = new ValidatorResolver($this->get(ReflectionService::class));
        try {
            return ['validators' => $this->describe($resolver->getBaseValidatorConjunction($class))];
        } catch (\Throwable $e) {
            return OracleValues::exception($e);
        }
    }

    private function describe(ValidatorInterface $validator): array
    {
        $description = [$validator::class, OracleValues::dump($validator->getOptions())];
        if ($validator instanceof AbstractCompositeValidator) {
            $description[] = array_map($this->describe(...), iterator_to_array($validator->getValidators(), false));
        } elseif ($validator instanceof AbstractGenericObjectValidator) {
            $properties = [];
            foreach ($validator->getPropertyValidators() as $property => $validators) {
                $properties[] = [$property, array_map($this->describe(...), iterator_to_array($validators, false))];
            }
            $description[] = $properties;
        }
        return $description;
    }

    /** Objects that are validated one after the other with the same resolver. */
    private function graphs(): array
    {
        $node = function (string $title, string $note = '', object ...$children): Own\Node {
            $node = new Own\Node($title, $note);
            foreach ($children as $position => $child) {
                $node->getChildren()->attach($child);
                $this->positions[spl_object_id($child)] = $position;
            }
            return $node;
        };
        $leaf = static function (Own\Node $node, Own\Leaf $leaf): Own\Node {
            $node->setLeaf($leaf);
            return $node;
        };
        $empty = $node('');
        $circle = $node('', 'too long');
        $circle->getChildren()->attach($circle);
        $this->positions[spl_object_id($circle)] = 0;
        $back = $leaf($node('', 'too long'), new Own\Leaf(''));
        $back->getLeaf()->setNode($back);
        $shared = $node('', 'too long');
        $child = $node('', 'too long');
        $first = $node('a', '', $child);
        $second = $node('b');
        $second->_setProperty('children', $first->getChildren());
        return [
            'valid' => [$node('a', 'b')],
            'invalid' => [$node('', 'too long')],
            'the same object twice' => [$empty, $empty],
            'the same object after another one' => [$empty, $node('a', 'too long'), $empty],
            'valid child' => [$node('', 'too long', $node('a'))],
            'invalid child' => [$node('a', '', $node('', 'too long'))],
            'invalid parent and child' => [$node('', 'too long', $node('', 'too long'))],
            'two children' => [$node('a', '', $node(''), $node('b', 'too long'))],
            'two children, the last valid' => [$node('', '', $node(''), $node('b'))],
            'grandchild' => [$node('a', '', $node('b', '', $node('')))],
            'shared child' => [$node('a', '', $shared, $node('b', '', $shared))],
            'shared storage' => [$child, $first, $second],
            'circle' => [$circle],
            'leaf' => [$leaf($node('a'), new Own\Leaf(''))],
            'leaf and note' => [$leaf($node('', 'too long'), new Own\Leaf('', 7))],
            'leaf alone' => [new Own\Leaf('', 7), new Own\Leaf('x', 0)],
            'leaf with a way back' => [$back],
            'leaf of a leaf first' => [(static function (Own\Leaf $leaf, Own\Node $node): Own\Leaf {
                $leaf->setNode($node);
                return $leaf;
            })(new Own\Leaf(''), $leaf($node(''), new Own\Leaf('')))],
            'without getter' => [new Own\WithoutGetter()],
            'constrained' => [new Own\Constrained(''), new Own\Constrained('a'), new Own\Constrained('abc'), new Own\Constrained('abcde')],
        ];
    }

    private function constraintCases(): array
    {
        $cases = [];
        foreach ([
            'The value does not match the expected pattern.',
            'The value {{ value }} does not match the expected pattern {{ pattern }}.',
            'The value %s does not match the expected pattern %s.',
            'The value %1$s does not match the expected pattern %2$s.',
            'LLL:EXT:test_validators/Resources/Private/Language/locallang.xlf:validator.regex.message',
            'test_validators.messages:validator.regex.message',
            'LLL:EXT:test_validators/Resources/Private/Language/locallang.xlf:missing',
        ] as $message) {
            $cases[] = [Assert\Regex::class, ['/^[A-Z]+$/', $message], 'foo'];
            $cases[] = [Assert\Regex::class, ['/^[A-Z]+$/', $message], 'FOO'];
        }
        foreach (['', 'a', 'abc', 'abcde', 'äöü', null] as $value) {
            $cases[] = [Assert\Length::class, ['min' => 2, 'max' => 4], $value];
            $cases[] = [Assert\Length::class, ['min' => 2], $value];
            $cases[] = [Assert\Length::class, ['max' => 2, 'maxMessage' => '{{ limit }} {{ value_length }} {{ value }}'], $value];
        }
        return $cases;
    }
}

function TestValidator(string $name): string
{
    return 'TYPO3Tests\\TestValidators\\Validation\\Validator\\' . $name;
}
