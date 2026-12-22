<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Extbase;

use PHPUnit\Framework\Attributes\Test;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Crypto\HashAlgo;
use TYPO3\CMS\Core\Crypto\HashService;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Http\UploadedFile;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScript;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Configuration\ConfigurationManagerInterface;
use TYPO3\CMS\Extbase\Domain\Model\FileReference;
use TYPO3\CMS\Extbase\DomainObject\AbstractDomainObject;
use TYPO3\CMS\Extbase\Mvc\Controller\Argument;
use TYPO3\CMS\Extbase\Mvc\Controller\Arguments;
use TYPO3\CMS\Extbase\Mvc\Controller\FileUploadConfiguration;
use TYPO3\CMS\Extbase\Mvc\Controller\MvcPropertyMappingConfigurationService;
use TYPO3\CMS\Extbase\Mvc\ExtbaseRequestParameters;
use TYPO3\CMS\Extbase\Mvc\Request;
use TYPO3\CMS\Extbase\Persistence\Generic\PersistenceManager;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;
use TYPO3\CMS\Extbase\Property\PropertyMapper;
use TYPO3\CMS\Extbase\Property\PropertyMappingConfiguration;
use TYPO3\CMS\Extbase\Reflection\ObjectAccess;
use TYPO3\CMS\Extbase\Service\FileHandlingService;
use TYPO3\CMS\Extbase\Validation\Validator\ValidatorInterface;
use TYPO3\CMS\Extbase\Validation\ValidatorResolver;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;
use TYPO3Rust\ExtbaseOracle as Own;
use TYPO3Rust\ExtbaseOracle\Account;
use TYPO3Rust\ExtbaseOracle\Code;
use TYPO3Rust\ExtbaseOracle\OracleValues;
use TYPO3Rust\ExtbaseOracle\ReplacedAccount;
use TYPO3Rust\ExtbaseOracle\ReplacingAccount;

require_once __DIR__ . '/OracleValues.php';
require_once __DIR__ . '/PropertyFixtures.php';

/**
 * Records for the Rust port what Extbase's property mapping makes of request data: the property
 * mapper with its converters (property_cases.php), ObjectAccess, the trusted properties of forms
 * and the file uploads. Persistent objects come from a stand-in of the persistence manager, the
 * accounts 1 to 3 exist.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/PropertyOracleTest.php
 */
final class PropertyOracleTest extends FunctionalTestCase
{
    private const UPLOADS = 'typo3/sysext/extbase/Tests/Functional/Mvc/Controller/Fixture/Uploads/';
    private const TABLES = ['sys_file_storage', 'sys_file', 'sys_file_metadata', 'sys_file_reference', 'sys_file_processedfile', 'sys_refindex'];

    protected array $testExtensionsToLoad = [
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/type_converter_test',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/file_upload',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/extbase_upload',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'encryptionKey' => '1234123412341234123412341234123412341234123412341234123412341234',
            'Objects' => [ReplacedAccount::class => ['className' => ReplacingAccount::class]],
        ],
    ];

    /** @var list<array{string, string}> */
    public static array $loads = [];

    #[Test]
    public function record(): void
    {
        $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
        $typoScript->setSetupArray([]);
        $GLOBALS['TYPO3_REQUEST'] = (new ServerRequest('https://example.com/'))
            ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE)
            ->withAttribute('frontend.typoscript', $typoScript);
        $this->get(ConfigurationManagerInterface::class)->setRequest($GLOBALS['TYPO3_REQUEST']);
        $this->replacePersistence();
        $this->prepareFiles();
        $fixture = [
            'environment' => $this->environment(),
            'convert' => [],
            'access' => [],
            'tokens' => [],
            'trusted' => [],
            'uploadConfigurations' => [],
            'uploads' => [],
        ];
        foreach (require __DIR__ . '/property_cases.php' as $name => $case) {
            $fixture['convert'][$name] = $this->convert($case);
        }
        foreach ($this->accessCases() as $case) {
            $fixture['access'][] = ['case' => OracleValues::dump($case)] + $this->access($case);
        }
        foreach ($this->tokenCases() as $case) {
            $fixture['tokens'][] = ['case' => $case] + $this->token($case);
        }
        foreach ($this->trustedCases() as $name => $case) {
            $fixture['trusted'][$name] = $this->trusted($case);
        }
        foreach ($this->uploadConfigurationCases() as $case) {
            $fixture['uploadConfigurations'][] = $this->uploadConfiguration($case);
        }
        foreach ($this->uploadCases() as $name => $case) {
            $fixture['uploads'][$name] = $this->upload($case);
        }
        $json = OracleValues::lines($fixture);
        $json = str_replace([Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')], ['/instance', '/repository'], $json);
        $json = preg_replace('/-[0-9a-f]{16}(?=[."])/', '-@random', $json);
        // FAL keeps the files of earlier cases in memory, so their uids are not used again.
        $json = preg_replace('/"uidLocal":\d+/', '"uidLocal":"@uid"', $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/property.json', $json);
        self::assertNotEmpty($fixture['convert']);
    }

    private function replacePersistence(): void
    {
        // The converters of the registry are no shared services.
        $mapper = $this->get(PropertyMapper::class);
        $registry = (new \ReflectionProperty($mapper, 'typeConverterRegistry'))->getValue($mapper);
        $converters = (new \ReflectionProperty($registry, 'typeConverters'))->getValue($registry);
        $converters['array'][AbstractDomainObject::class][20]->injectPersistenceManager(new class extends PersistenceManager {
            public function __construct() {}

            public function getObjectByIdentifier(string|int $identifier, ?string $objectType = null, bool $useLazyLoading = false): ?object
            {
                PropertyOracleTest::$loads[] = [$identifier, $objectType];
                return PropertyOracleTest::account($identifier, $objectType);
            }
        });
    }

    public static function account(string $identifier, string $class): ?Account
    {
        if (!is_a($class, Account::class, true) || !in_array((int)$identifier, [1, 2, 3], true)) {
            return null;
        }
        $account = new $class();
        $account->_setProperty('uid', (int)$identifier);
        $account->_setProperty('pid', 1);
        $account->setName('Account ' . (int)$identifier);
        if ((int)$identifier === 1) {
            $child = new Account();
            $child->setName('Child');
            $account->getChildren()->attach($child);
        }
        return $account;
    }

    private function prepareFiles(): void
    {
        $pool = $this->get(ConnectionPool::class);
        $flex = '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF">'
            . '<field index="basePath"><value index="vDEF">fileadmin/</value></field><field index="pathType"><value index="vDEF">relative</value></field>'
            . '<field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>';
        $pool->getConnectionForTable('sys_file_storage')->insert('sys_file_storage', [
            'uid' => 1, 'pid' => 0, 'tstamp' => 1700000000, 'crdate' => 1700000000, 'name' => 'fileadmin', 'driver' => 'Local', 'configuration' => $flex,
            'is_default' => 1, 'is_browsable' => 1, 'is_public' => 1, 'is_writable' => 1, 'is_online' => 1, 'auto_extract_metadata' => 0,
        ]);
        $pool->getConnectionForTable('sys_file')->insert('sys_file', [
            'uid' => 1, 'pid' => 0, 'tstamp' => 1700000000, 'last_indexed' => 1700000000, 'storage' => 1, 'type' => 1, 'identifier' => '/user_upload/file.txt',
            'identifier_hash' => sha1('/user_upload/file.txt'), 'folder_hash' => sha1('/user_upload/'), 'extension' => 'txt', 'mime_type' => 'text/plain',
            'name' => 'file.txt', 'sha1' => sha1('text'), 'size' => 4, 'creation_date' => 1700000000, 'modification_date' => 1700000000,
        ]);
        $pool->getConnectionForTable('sys_file_reference')->insert('sys_file_reference', [
            'uid' => 1, 'pid' => 1, 'uid_local' => 1, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'image',
        ]);
        $this->resetFiles();
    }

    private function resetFiles(): void
    {
        $folder = Environment::getPublicPath() . '/fileadmin/user_upload';
        GeneralUtility::rmdir($folder, true);
        GeneralUtility::mkdir_deep($folder);
        file_put_contents($folder . '/file.txt', 'text');
        touch($folder . '/file.txt', 1700000000);
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_file')->update('sys_file', ['size' => 4, 'sha1' => sha1('text')], ['uid' => 1]);
        foreach (['sys_file', 'sys_file_metadata'] as $table) {
            $connection = $this->get(ConnectionPool::class)->getConnectionForTable($table);
            $connection->executeStatement('DELETE FROM ' . $table . ' WHERE uid > 1');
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
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file');
        $rows = $schema = [];
        foreach (self::TABLES as $table) {
            $rows[$table] = $connection->select(['*'], $table)->fetchAllAssociative();
            $schema[] = $connection->executeQuery('SELECT sql FROM sqlite_master WHERE type = "table" AND name = "' . $table . '"')->fetchOne();
        }
        return [
            'packages' => $packages,
            'schema' => $schema,
            'rows' => $rows,
            'tca' => array_intersect_key($GLOBALS['TCA'], array_flip(self::TABLES)),
            'confVars' => [
                'SYS' => array_intersect_key($GLOBALS['TYPO3_CONF_VARS']['SYS'], array_flip(['encryptionKey', 'Objects', 'textfile_ext', 'mediafile_ext', 'miscfile_ext', 'FileInfo', 'UTF8filesystem'])),
                'BE' => ['fileDenyPattern' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern'] ?? null],
            ],
        ];
    }

    private function configuration(?array $calls): ?PropertyMappingConfiguration
    {
        if ($calls === null) {
            return null;
        }
        $configuration = new PropertyMappingConfiguration();
        foreach ($calls as $call) {
            [$method, $path] = $call;
            $arguments = array_slice($call, 2);
            $method = match ($method) {
                'option' => 'setTypeConverterOption',
                'options' => 'setTypeConverterOptions',
                default => $method,
            };
            ($path === '' ? $configuration : $configuration->forProperty($path))->{$method}(...$arguments);
        }
        return $configuration;
    }

    private function convert(array $case): array
    {
        [$source, $target] = $case;
        $calls = $case[2] ?? null;
        $mapper = $this->get(PropertyMapper::class);
        [$now, $result] = OracleValues::atOneTime(function () use ($mapper, $source, $target, $calls): array {
            self::$loads = [];
            $mapper->resetMessages();
            try {
                return ['result' => OracleValues::dump($mapper->convert($source, $target, $this->configuration($calls)))];
            } catch (\Throwable $e) {
                return OracleValues::exception($e);
            }
        });
        return [
            'source' => OracleValues::dump($source),
            'target' => $target,
            'configuration' => $calls === null ? null : OracleValues::dump($calls),
            'now' => $now,
        ] + $result + ['messages' => OracleValues::result($mapper->getMessages()), 'loads' => self::$loads];
    }

    private function accessCases(): array
    {
        $names = ['name', 'uid', 'pid', 'age', 'active', 'admin', 'secret', 'note', 'first_name', 'firstName', 'FirstName', 'lateText', 'children', 'codes', 'untyped', 'unknown', 'label', 'with', 'parent', 'parent.name', 'parent.parent', 'parent.parent.name', 'parent.age.x', 'children[0]', 'NAME', '_localizedUid', '', 'a..b', 'a[', '.name', 'born', 'value'];
        $cases = [];
        foreach ($names as $name) {
            foreach (['getProperty', 'getPropertyPath', 'isPropertyGettable', 'isPropertySettable'] as $method) {
                $cases[] = [$method, 'account', $name];
            }
        }
        foreach (['name', 'missing', '0', 'a.b', 'nested', 'nested.x', 'nested.missing', 'nested.x.y', 'account.name'] as $name) {
            foreach (['getProperty', 'getPropertyPath', 'isPropertyGettable'] as $method) {
                $cases[] = [$method, 'array', $name];
            }
        }
        foreach (['0', '1', '2', '0.name', 'name'] as $name) {
            $cases[] = ['getProperty', 'storage', $name];
            $cases[] = ['getPropertyPath', 'storage', $name];
        }
        $cases[] = ['getPropertyPath', 'account', 'children.0.name'];
        $cases[] = ['getPropertyPath', 'account', 'codes.0.code'];
        $cases[] = ['getGettableProperties', 'code', ''];
        $cases[] = ['getGettableProperties', 'account', ''];
        $cases[] = ['getGettablePropertyNames', 'account', ''];
        $scalars = ['5', 'abc', '5abc', '1.5', '', ' 7 ', 5, 0, 1.5, 2.0, true, false, null, ['x']];
        foreach (['name', 'age', 'level', 'ratio', 'active', 'options', 'note', 'count', 'either', 'untyped', 'admin', 'secret', 'unknown', 'uid', 'pid', 'first_name', 'firstName', 'parent.name', 'parent.unknown', 'parent.parent.name', 'children', 'codes', 'parent', 'with'] as $name) {
            foreach ($scalars as $value) {
                $cases[] = ['setProperty', 'account', $name, $value];
            }
        }
        $cases[] = ['setProperty', 'account', 'nothing', 'x'];
        $cases[] = ['setProperty', 'account', 'pair', 'x'];
        foreach (['born', 'seen', 'name', 'untyped'] as $name) {
            foreach (['date', 'immutable'] as $value) {
                $cases[] = ['setProperty', 'account', $name, ['value' => $value]];
            }
        }
        foreach (['children', 'codes', 'parent', 'code', 'name'] as $name) {
            foreach (['storage', 'childStorage', 'emptyStorage', 'childArray', 'otherAccount', 'otherCode'] as $value) {
                $cases[] = ['setProperty', 'account', $name, ['value' => $value]];
            }
        }
        return $cases;
    }

    private function access(array $case): array
    {
        [$method, $subject, $name] = $case;
        $child = new Account();
        $child->setName('Child');
        $second = new Account();
        $second->setName('Second');
        $parent = new Account();
        $parent->setName('Parent');
        $account = new Account();
        $account->setName('Account');
        $account->_setProperty('uid', 12);
        $account->setParent($parent);
        $account->getChildren()->attach($child);
        $account->getChildren()->attach($second);
        $account->getCodes()->attach(new Code('one'));
        $storage = static function (object ...$objects): ObjectStorage {
            $storage = new ObjectStorage();
            array_map($storage->attach(...), $objects);
            return $storage;
        };
        $third = new Account();
        $third->setName('Third');
        $subjects = [
            'account' => $account,
            'array' => ['name' => 'x', 0 => 'zero', 'nested' => ['x' => 'y'], 'account' => $account],
            'storage' => $account->getChildren(),
            'code' => new Code('one'),
        ];
        $values = [
            'date' => new \DateTime('@1700000000'),
            'immutable' => new \DateTimeImmutable('@1700000000'),
            'storage' => $storage(new Code('new')),
            'childStorage' => $storage($child, $third),
            'emptyStorage' => $storage(),
            'childArray' => [$third, $second],
            'otherAccount' => $third,
            'otherCode' => new Code('new'),
        ];
        $subject = $subjects[$subject];
        $before = OracleValues::dump($subject);
        $changes = static fn() => array_filter(
            (array)OracleValues::dump($subject)['properties'],
            static fn(mixed $value, string $name) => json_encode($value) !== json_encode(((array)$before['properties'])[$name]),
            ARRAY_FILTER_USE_BOTH
        );
        try {
            if ($method !== 'setProperty') {
                $arguments = $name === '' && str_starts_with($method, 'getGettable') ? [] : [$name];
                return ['result' => OracleValues::dump(ObjectAccess::$method($subject, ...$arguments))];
            }
            $value = $case[3];
            $value = isset($value['value']) ? $values[$value['value']] : $value;
            return ['result' => ObjectAccess::setProperty($subject, $name, $value), 'changes' => (object)$changes()];
        } catch (\Throwable $e) {
            return OracleValues::exception($e) + ($method === 'setProperty' ? ['changes' => (object)$changes()] : []);
        }
    }

    private function tokenCases(): array
    {
        return [
            [[], ''],
            [['field1'], ''],
            [['field1', 'field2'], ''],
            [['field1', 'field[subfield1]', 'field[subfield2]', 'field1'], ''],
            [['field1', 'field[subfield1][]', 'field[subfield1][]', 'field[subfield2]'], ''],
            [['field1', 'field2', 'field2[bla]', 'field2[blubb]'], ''],
            [['field1', 'field2[bla]', 'field2[bla][blubb][blubb]'], ''],
            [['field1', 'field2[bla]', 'field2[blubb]', 'field2'], ''],
            [['field1', 'field2[bla][blubb][blubb]', 'field2[bla]'], ''],
            [['field1', 'field2[][bla]'], ''],
            [['a[0]', 'a[1]'], ''],
            [['a[ü/"]'], ''],
            [['tx_blog[blog][title]', 'tx_blog[blog][__identity]', 'other[x]'], 'tx_blog'],
            [['other[x]'], 'tx_blog'],
            [['tx_blog'], 'tx_blog'],
        ];
    }

    private function token(array $case): array
    {
        try {
            return ['result' => $this->get(MvcPropertyMappingConfigurationService::class)->generateTrustedPropertiesToken(...$case)];
        } catch (\Throwable $e) {
            return OracleValues::exception($e);
        }
    }

    private function trustedCases(): array
    {
        $new = ['account[name]', 'account[parent][name]'];
        $edit = ['account[__identity]', 'account[name]', 'account[parent][__identity]', 'account[parent][name]', 'account[children][0][__identity]', 'account[children][0][name]'];
        $name = ['name' => 'x'];
        return [
            'new object' => [$new, 'token', $name],
            'new object, both levels' => [$new, 'token', ['name' => 'x', 'parent' => ['name' => 'p']]],
            'new object, a field too much' => [$new, 'token', ['name' => 'x', 'level' => '9']],
            'new object, a nested field too much' => [$new, 'token', ['name' => 'x', 'parent' => ['name' => 'p', 'level' => '9']]],
            'new object, but one is named' => [$new, 'token', ['__identity' => '1', 'name' => 'x']],
            'new object, but a nested one is named' => [$new, 'token', ['name' => 'x', 'parent' => ['__identity' => '2', 'name' => 'x']]],
            'only an identity' => [['account[__identity]'], 'token', ['__identity' => '1']],
            'only an identity, but changed' => [['account[__identity]'], 'token', ['__identity' => '1', 'name' => 'x']],
            'edited object' => [$edit, 'token', ['__identity' => '1', 'name' => 'x']],
            'edited object with children' => [$edit, 'token', ['__identity' => '1', 'name' => 'x', 'children' => [['__identity' => '2', 'name' => 'c']], 'parent' => ['__identity' => '3', 'name' => 'p']]],
            'edited object, a child too much' => [$edit, 'token', ['__identity' => '1', 'children' => [['__identity' => '2'], ['__identity' => '3']]]],
            'edited object with null as identity' => [$edit, 'token', ['__identity' => null, 'name' => 'x']],
            'edited object, but created' => [$edit, 'token', $name],
            'edited object, but a nested one created' => [$edit, 'token', ['__identity' => '1', 'parent' => $name]],
            'edited object, a field too much' => [$edit, 'token', ['__identity' => '1', 'level' => '9']],
            'another argument' => [['other[name]'], 'token', $name],
            'argument without fields' => [['account'], 'token', $name],
            'argument without fields, uid only' => [['account'], 'token', '1'],
            'no fields' => [[], 'token', $name],
            'type in the form' => [['account[__type]', 'account[name]'], 'token', ['__type' => Account::class, 'name' => 'x']],
            'no token' => [$new, 'null', $name],
            'no token, uid only' => [$new, 'null', '1'],
            'token as array' => [$new, 'array', $name],
            'token as integer' => [$new, 'integer', $name],
            'empty token' => [$new, 'empty', $name],
            'short token' => [$new, 'short', $name],
            'hmac without fields' => [$new, 'hmacOnly', $name],
            'fields without hmac' => [$new, 'unsigned', $name],
            'changed fields' => [$new, 'changedFields', ['name' => 'x', 'level' => '9']],
            'changed hmac' => [$new, 'changedHmac', $name],
            'changed end of the hmac' => [$new, 'changedEnd', $name],
            'hmac in upper case' => [$new, 'upperCase', $name],
            'hmac without scope' => [$new, 'noScope', $name],
            'hmac of another scope' => [$new, 'otherScope', $name],
            'hmac of another key' => [$new, 'otherKey', $name],
            'sha1 hmac' => [$new, 'sha1', $name],
            'signed garbage' => [$new, 'garbage', $name],
            'signed number' => [$new, 'number', $name],
            'signed serialization' => [$new, 'serialized', $name],
            'signed zero for the identity' => [$new, 'zeroIdentity', ['__identity' => '1', 'name' => 'x']],
            'signed null for the identity' => [$new, 'nullIdentity', ['__identity' => '1', 'name' => 'x']],
        ];
    }

    private function trusted(array $case): array
    {
        [$fields, $manipulation, $source] = $case;
        $service = $this->get(MvcPropertyMappingConfigurationService::class);
        $hashService = new HashService();
        $scope = 'TYPO3\\CMS\\Extbase\\Security\\HashScope::';
        $sign = static fn(string $text) => $text . $hashService->hmac($text, $scope . '__trustedProperties', HashAlgo::SHA3_256);
        $token = $service->generateTrustedPropertiesToken($fields);
        $payload = substr($token, 0, -64);
        $token = match ($manipulation) {
            'token' => $token,
            'null' => null,
            'array' => [$token],
            'integer' => 5,
            'empty' => '',
            'short' => 'string with less than 64 characters',
            'hmacOnly' => substr($token, -64),
            'unsigned' => $payload,
            'changedFields' => str_replace('"name":1', '"name":1,"level":1', $token),
            'changedHmac' => $payload . ($token[-64] === '0' ? '1' : '0') . substr($token, -63),
            'changedEnd' => substr($token, 0, -1) . ($token[-1] === '0' ? '1' : '0'),
            'upperCase' => $payload . strtoupper(substr($token, -64)),
            'noScope' => $payload . $hashService->hmac($payload, 'x', HashAlgo::SHA3_256),
            'otherScope' => $payload . $hashService->hmac($payload, $scope . '@request', HashAlgo::SHA3_256),
            'otherKey' => $payload . hash_hmac('sha3-256', $payload, 'other' . $scope . '__trustedProperties'),
            'sha1' => $payload . $hashService->hmac($payload, $scope . '__trustedProperties', HashAlgo::SHA1),
            'garbage' => $sign('garbage'),
            'number' => $sign('5'),
            'serialized' => $sign('a:1:{s:3:"foo";s:3:"bar";}'),
            'zeroIdentity' => $sign('{"account":{"__identity":0,"name":1}}'),
            'nullIdentity' => $sign('{"account":{"__identity":null,"name":1}}'),
        };
        $arguments = new Arguments();
        $arguments->addNewArgument('account', Account::class);
        $parameters = new ExtbaseRequestParameters();
        $parameters->setArgument('__trustedProperties', $token);
        $request = new Request((new ServerRequest())->withAttribute('extbase', $parameters));
        $mapper = $this->get(PropertyMapper::class);
        $mapper->resetMessages();
        $record = ['fields' => $fields, 'token' => OracleValues::dump($token), 'source' => OracleValues::dump($source)];
        try {
            $service->initializePropertyMappingConfigurationFromRequest($request, $arguments);
        } catch (\Throwable $e) {
            return $record + OracleValues::exception($e);
        }
        try {
            $result = $mapper->convert($source, Account::class, $arguments->getArgument('account')->getPropertyMappingConfiguration());
            return $record + ['result' => OracleValues::dump($result)];
        } catch (\Throwable $e) {
            return $record + OracleValues::exception($e);
        }
    }

    private function uploadConfigurationCases(): array
    {
        $rule = ['required' => true];
        $folder = '1:/user_upload/';
        $cases = [
            [[], $folder, 'file', FileReference::class],
            [$rule, $folder, 'file', 'string'],
            [$rule, $folder, 'file.name', FileReference::class],
        ];
        foreach (['', 'user_upload', ':/user_upload/', '1:', 'x:/user_upload/', '1.5:/x/', '1:/', '0:/x/', '-1:/x/'] as $folderName) {
            $cases[] = [$rule, $folderName, 'file', FileReference::class];
        }
        foreach ([
            ['minFiles' => 3, 'maxFiles' => 2], ['minFiles' => 2, 'maxFiles' => 2], ['required' => true, 'maxFiles' => 0], ['required' => true, 'minFiles' => 0], ['minFiles' => '2', 'maxFiles' => '3'],
            ['required' => false, 'maxFiles' => null], ['required' => '1'], ['unknown' => 1],
            ['allowedMimeTypes' => ['image/jpeg']], ['allowedMimeTypes' => ['image/jpeg'], 'mimeType' => ['allowedMimeTypes' => ['image/png']]], ['allowedMimeTypes' => 'image/jpeg'], ['mimeType' => []], ['mimeType' => ['unknown' => 1]], ['mimeType' => ['ignoreFileExtensionCheck' => true]],
            ['imageDimensions' => ['maxWidth' => 5], 'fileSize' => ['maximum' => '1M'], 'fileExtension' => ['allowedFileExtensions' => ['jpg']], 'mimeType' => ['allowedMimeTypes' => ['image/jpeg']]],
        ] as $validation) {
            $cases[] = [$validation, $folder, 'file', FileReference::class];
        }
        return $cases;
    }

    private function uploadConfiguration(array $case): array
    {
        [$validation, $folder, $property, $target] = $case;
        $record = ['validation' => OracleValues::dump($validation), 'folder' => $folder, 'property' => $property, 'target' => $target];
        try {
            $upload = (new FileUploadConfiguration($property))->initializeWithConfiguration(['validation' => $validation, 'uploadFolder' => $folder]);
            $upload->ensureValidConfiguration($target);
            $validators = array_map(static fn(ValidatorInterface $validator) => [$validator::class, OracleValues::dump($validator->getOptions())], $upload->getValidators());
            return $record + ['result' => [$upload->getMinFiles(), $upload->getMaxFiles(), $validators]];
        } catch (\Throwable $e) {
            return $record + OracleValues::exception($e);
        }
    }

    private function uploadCases(): array
    {
        $upload = 'TYPO3Tests\\ExtbaseUpload\\Domain\\Model\\Singlefile';
        $model = 'TYPO3Tests\\FileUpload\\Domain\\Model\\';
        $cases = [];
        foreach (['test.jpg', 'test.txt', 'test.exe', 'test.php', 'test.pdf', 'test.webp', 'test.html', 'test.xml', 'test-is-exe.txt', 'test-is-jpg.exe', 'test-is-jpg.txt', 'test-is-pdf.txt', 'test-is-webp.jpg'] as $file) {
            foreach (['fileUnrestrictedSingle', 'fileImageSingle', 'fileAppSingle', 'fileExtensionSingle', 'fileExtensionstorageSingle', 'fileExtensionstorageplusSingle', 'fileImageMulti', 'fileExtensionMulti'] as $property) {
                $files = str_ends_with($property, 'Multi') ? [[$file, $file], ['test.jpg', 'test.jpg']] : [[$file, $file]];
                $cases[$property . ' ' . $file] = [$upload, [$property => $files]];
            }
        }
        $jpg = static fn(string $name = 'test.jpg'): array => ['test.jpg', $name];
        return $cases + [
            'single' => [$model . 'FileReferencePropertySingle', ['file' => [$jpg()]]],
            'single, required' => [$model . 'FileReferencePropertySingle', []],
            'single, two files' => [$model . 'FileReferencePropertySingle', ['file' => [$jpg('a.jpg'), $jpg('b.jpg')]]],
            'single, has a file' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1]],
            'single, has a file and gets one' => [$model . 'FileReferencePropertySingle', ['file' => [$jpg()]], ['existing' => 1]],
            'single, replaced' => [$model . 'FileReferencePropertySingle', ['file' => [$jpg()]], ['existing' => 1, 'delete' => [['file', 1]]]],
            'single, deleted but required' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1, 'delete' => [['file', 1]]]],
            'single, deleting another file' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1, 'delete' => [['file', 2]]]],
            'single, deleting of another property' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1, 'delete' => [['uid', 1]]]],
            'single, deleting without signature' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1, 'delete' => [['file', 1]], 'signature' => 'none']],
            'single, deleting with the signature of another scope' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1, 'delete' => [['file', 1]], 'signature' => 'scope']],
            'single, deleting after a validation error' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1, 'delete' => [['file', 1]], 'originalRequest' => true]],
            'single, deleting without POST' => [$model . 'FileReferencePropertySingle', [], ['existing' => 1, 'delete' => [['file', 1]], 'method' => 'GET', 'configured' => true]],
            'single, property not trusted' => [$model . 'FileReferencePropertySingle', ['file' => [$jpg()]], ['trusted' => false]],
            'single, without POST' => [$model . 'FileReferencePropertySingle', ['file' => [$jpg()]], ['method' => 'GET']],
            'single, a file too big' => [$model . 'FileReferencePropertySingle', ['file' => [['big', 'big.jpg']]]],
            'multiple' => [$model . 'FileReferencePropertyMultiple', ['files' => [$jpg('a.jpg'), $jpg('b.jpg')]]],
            'multiple, same name' => [$model . 'FileReferencePropertyMultiple', ['files' => [$jpg(), $jpg()]]],
            'multiple, too many' => [$model . 'FileReferencePropertyMultiple', ['files' => [$jpg('a.jpg'), $jpg('b.jpg'), $jpg('c.jpg')]]],
            'multiple, too many with the existing' => [$model . 'FileReferencePropertyMultiple', ['files' => [$jpg('a.jpg'), $jpg('b.jpg')]], ['existing' => 1]],
            'multiple, one replaced' => [$model . 'FileReferencePropertyMultiple', ['files' => [$jpg('a.jpg'), $jpg('b.jpg')]], ['existing' => 1, 'delete' => [['files', 1]]]],
            'multiple, required' => [$model . 'FileReferencePropertyMultiple', []],
            'multiple, wrong and right' => [$model . 'FileReferencePropertyMultiple', ['files' => [['test.pdf', 'a.pdf'], $jpg('b.jpg')]]],
            'both properties' => [$model . 'FileUploadMultipleProperties', ['file' => [$jpg('a.jpg')], 'files' => [$jpg('b.jpg')]]],
            'both properties, one missing' => [$model . 'FileUploadMultipleProperties', ['file' => [$jpg('a.jpg')]]],
            'storage of uploaded files' => [$model . 'Dto\\FileUploadObjectStorageUploadedFile', ['files' => [$jpg()]]],
            'XCLASS' => [$model . 'ModelWithTextfield', ['file' => [$jpg()]]],
            'missing folder' => [$model . 'FileReferencePropertySingle', ['file' => [$jpg()]], ['createFolder' => false]],
            'without getter and setter' => [Own\HalfUpload::class, ['withoutGetter' => [$jpg('a.jpg')], 'withoutSetter' => [$jpg('b.jpg')], 'text' => [$jpg('c.jpg')]]],
            'deleting an object that is no file' => [Own\HalfUpload::class, [], ['account' => 1, 'delete' => [['account', 1]]]],
            'configured by the controller, no file reference' => [Own\HalfUpload::class, ['text' => [$jpg('a.jpg')]], ['add' => 'text']],
            'configured by the controller, denied name' => [Own\HalfUpload::class, ['text' => [['test.txt', 'a.php']]], ['add' => 'text']],
            'same name again' => [$upload, ['fileUnrestrictedSingle' => [['test.txt', 'file.txt']]]],
            'path in the name' => [$upload, ['fileUnrestrictedSingle' => [['test.txt', '../../evil.txt']]]],
            'special characters' => [$upload, ['fileUnrestrictedSingle' => [['test.txt', 'Übung & "mehr".TXT']]]],
            'denied names' => [$upload, ['fileUnrestrictedMulti' => [['test.txt', 'a.php'], ['test.txt', 'a.phtml'], ['test.txt', '.htaccess'], ['test.txt', 'a.php.txt'], ['test.txt', "a\nb.txt"]]]],
            'no extension' => [$upload, ['fileUnrestrictedSingle' => [['test.txt', 'readme']]]],
            'unknown extension' => [$upload, ['fileUnrestrictedSingle' => [['test.txt', 'a.whatever']]]],
        ];
    }

    /** What ActionController does with an uploaded file, without the property mapping. */
    private function upload(array $case): array
    {
        [$class, $files] = $case;
        $options = ($case[2] ?? []) + ['existing' => 0, 'delete' => [], 'signature' => 'valid', 'method' => 'POST', 'trusted' => true, 'originalRequest' => false, 'configured' => false, 'createFolder' => true, 'account' => 0, 'add' => null];
        $this->resetFiles();
        $temporary = Environment::getProjectPath() . '/typo3temp/uploads';
        GeneralUtility::rmdir($temporary, true);
        GeneralUtility::mkdir_deep($temporary);
        $uploaded = $record = [];
        foreach ($files as $property => $list) {
            foreach ($list as $index => [$source, $name]) {
                $path = $temporary . '/' . $property . $index;
                $source === 'big'
                    ? file_put_contents($path, file_get_contents(ORIGINAL_ROOT . self::UPLOADS . 'test.jpg') . str_repeat("\0", 2 * 1024 * 1024))
                    : copy(ORIGINAL_ROOT . self::UPLOADS . $source, $path);
                $uploaded[$property][] = new UploadedFile($path, filesize($path), UPLOAD_ERR_OK, $name, 'application/octet-stream');
            }
        }
        $implementation = GeneralUtility::getClassName($class);
        $value = new $implementation();
        if ($options['existing'] > 0) {
            $reference = new FileReference();
            $reference->_setProperty('uid', $options['existing']);
            $value instanceof \TYPO3Tests\FileUpload\Domain\Model\FileReferencePropertySingle
                ? $value->setFile($reference)
                : $value->getFiles()->attach($reference);
        }
        if ($options['account'] > 0) {
            $value->setAccount(self::account((string)$options['account'], Account::class));
        }
        $hashService = new HashService();
        $deletions = array_map(static function (array $deletion) use ($options, $hashService): string {
            $json = json_encode(['property' => $deletion[0], 'fileReference' => $deletion[1]]);
            return match ($options['signature']) {
                'valid' => $hashService->appendHmac($json, '@delete'),
                'none' => $json,
                'scope' => $hashService->appendHmac($json, 'other'),
            };
        }, $options['delete']);
        $argument = new Argument('item', $class);
        $argument->setValidator($this->get(ValidatorResolver::class)->createValidator('Conjunction'));
        $argument->setValue($value);
        $argument->setUploadedFiles($uploaded);
        if ($options['trusted']) {
            $argument->getPropertyMappingConfiguration()->allowProperties('uid', ...array_keys($files));
        }
        $arguments = new Arguments();
        $arguments->addArgument($argument);
        $request = $this->uploadRequest($options, $deletions);
        $service = $this->get(FileHandlingService::class);
        $record = ['class' => $class, 'files' => (object)$files, 'options' => $options, 'deletions' => $deletions];
        try {
            $service->initializeFileUploadConfigurationsFromRequest($options['configured'] ? $request->withMethod('POST') : $request, $arguments);
            $service->initializeFileUploadDeletionConfigurationsFromRequest($request, $arguments);
            $configuration = $argument->getFileHandlingServiceConfiguration();
            if ($options['add'] !== null) {
                $configuration->addFileUploadConfiguration(
                    (new FileUploadConfiguration($options['add']))
                        ->setUploadFolder('1:/user_upload/')
                        ->addValidator($this->get(ValidatorResolver::class)->createValidator('FileName'))
                );
            }
            if (!$options['createFolder']) {
                $configuration->getFileUploadConfigurationForProperty('file')->setCreateUploadFolderIfNotExist(false);
            }
            $record['configured'] = [];
            foreach ($configuration->getFileUploadConfigurations() as $upload) {
                $record['configured'][] = [
                    $upload->getPropertyName(),
                    $upload->getUploadFolder(),
                    $upload->getMinFiles(),
                    $upload->getMaxFiles(),
                    $upload->isAddRandomSuffix(),
                    $upload->isCreateUploadFolderIfNotExist(),
                    $upload->getDuplicationBehavior()->value,
                    array_map(get_class(...), $upload->getValidators()),
                    $argument->getPropertyMappingConfiguration()->shouldSkip($upload->getPropertyName()),
                ];
            }
            $record['deleted'] = [];
            foreach ($configuration->getFileUploadDeletionConfigurations() as $deletion) {
                $record['deleted'][] = [$deletion->getPropertyName(), $deletion->getFileReferenceUids()];
            }
            $result = $configuration->validateFileOperations($argument);
            $record['errors'] = OracleValues::result($result);
            if (!$result->hasErrors() && $deletions === []) {
                $service->mapUploadedFilesToArgument($argument);
                $record['value'] = OracleValues::dump($value);
                foreach ($this->storedReferences($value) as $reference) {
                    $record['references'][] = [$reference->getOriginalFile()->getIdentifier(), str_starts_with((string)$reference->getReferenceProperty('uid'), 'NEW_')];
                }
            }
        } catch (\Throwable $e) {
            $record += OracleValues::exception($e);
        }
        return $record + ['stored' => $this->storedFiles(), 'rows' => $this->fileRows()];
    }

    private function uploadRequest(array $options, array $deletions): Request
    {
        $parameters = new ExtbaseRequestParameters();
        $parameters->setControllerExtensionName('ExtbaseUpload');
        $parameters->setPluginName('Pi1');
        $request = (new ServerRequest('https://example.com/', $options['method']))
            ->withParsedBody(['tx_extbaseupload_pi1' => ['@delete' => ['item' => $deletions]]]);
        if ($options['originalRequest']) {
            $parameters->setOriginalRequest(new Request($request->withAttribute('extbase', new ExtbaseRequestParameters())));
        }
        return new Request($request->withAttribute('extbase', $parameters));
    }

    /** @return list<\TYPO3\CMS\Core\Resource\FileReference> */
    private function storedReferences(object $value): array
    {
        $references = [];
        foreach ($value->_getProperties() as $property) {
            $list = $property instanceof ObjectStorage ? $property->toArray() : [$property];
            foreach ($list as $reference) {
                if ($reference instanceof FileReference && $reference->getUid() === null) {
                    $references[] = $reference->getOriginalResource();
                }
            }
        }
        return $references;
    }

    private function storedFiles(): array
    {
        $root = Environment::getPublicPath() . '/fileadmin/';
        $files = [];
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($root, \FilesystemIterator::SKIP_DOTS)) as $file) {
            $files[] = [substr($file->getPathname(), strlen($root)), sha1_file($file->getPathname())];
        }
        // Random parts must not decide on the order.
        usort($files, static fn(array $a, array $b) => preg_replace('/-[0-9a-f]{16}/', '', $a[0]) <=> preg_replace('/-[0-9a-f]{16}/', '', $b[0]));
        return $files;
    }

    private function fileRows(): array
    {
        return $this->get(ConnectionPool::class)->getConnectionForTable('sys_file')
            ->select(['storage', 'type', 'identifier', 'extension', 'mime_type', 'name', 'size', 'missing'], 'sys_file', [], [], ['uid' => 'ASC'])
            ->fetchAllAssociative();
    }
}
