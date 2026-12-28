<?php

/*
 * Records the command `form:cleanup:uploads`: which folders it deletes, and what stays.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/CleanupCommandOracleTest.php
 */

declare(strict_types=1);

namespace TYPO3\CMS\Form\Command {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Form\Service {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\RustOracle\Form {

    use TYPO3\CMS\Core\Database\ConnectionPool;
    use TYPO3\CMS\Core\Utility\GeneralUtility;
    use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;

    require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';

    final class CleanupCommandOracleTest extends BackendModulesOracleTest
    {
        protected const FIXTURE = '../../../form/tests/fixtures/cleanup-command.json';

        protected array $coreExtensionsToLoad = ['fluid_styled_content', 'form'];

        /** In 2035: the folders of a test, which are created now, are old then. */
        private const NOW = 2058399000;

        private const HOUR = 3600;

        private const ROOTS = ['fileadmin', 'outside'];

        /** Folders with the hours since their last change. */
        private const FOLDERS = [
            'fileadmin/user_upload/form_0000000000000000000000000000000000000001' => 400,
            'fileadmin/user_upload/form_0000000000000000000000000000000000000002' => 336,
            'fileadmin/user_upload/form_0000000000000000000000000000000000000003' => 337,
            'fileadmin/user_upload/form_0000000000000000000000000000000000000004' => 1,
            'fileadmin/user_upload/form_000000000000000000000000000000000000000g' => 400,
            'fileadmin/user_upload/form_00000000000000000000000000000000000005' => 400,
            'fileadmin/user_upload/FORM_0000000000000000000000000000000000000006' => 400,
            'fileadmin/user_upload/other' => 400,
            'fileadmin/user_upload/other/form_0000000000000000000000000000000000000007' => 400,
            'fileadmin/more/form_abcdefabcdefabcdefabcdefabcdefabcdefabcd' => 400,
            'fileadmin/more/form_abcdefabcdefabcdefabcdefabcdefabcdefabcd/deep' => 1,
            'outside' => 400,
            'outside/form_0000000000000000000000000000000000000008' => 400,
        ];

        private const LINKS = ['fileadmin/more/form_9999999999999999999999999999999999999999' => '../../outside'];

        protected function setUp(): void
        {
            parent::setUp();
            foreach (self::ROOTS as $root) {
                exec('rm -rf ' . escapeshellarg($this->instancePath . '/' . $root));
            }
            foreach (self::files() as $file) {
                GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
                file_put_contents($this->instancePath . '/' . $file, $file);
            }
            foreach (self::LINKS as $link => $target) {
                symlink($target, $this->instancePath . '/' . $link);
            }
            foreach (self::folderTimes() as $folder => $time) {
                touch($this->instancePath . '/' . $folder, $time);
            }
            $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_storage');
            $connection->executeStatement('DELETE FROM sys_file_storage');
            $connection->insert('sys_file_storage', [
                'uid' => 1, 'pid' => 0, 'name' => 'fileadmin', 'driver' => 'Local', 'is_browsable' => 1, 'is_default' => 1, 'is_public' => 1, 'is_writable' => 1, 'is_online' => 1, 'processingfolder' => '',
                'configuration' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="basePath"><value index="vDEF">fileadmin/</value></field><field index="pathType"><value index="vDEF">relative</value></field><field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>',
            ]);
        }

        private static function files(): array
        {
            $files = ['outside/kept.txt', 'fileadmin/user_upload/form_1111111111111111111111111111111111111111'];
            foreach (array_keys(self::FOLDERS) as $folder) {
                array_push($files, $folder . '/one.txt', $folder . '/two.txt');
            }
            return $files;
        }

        private static function folderTimes(): array
        {
            // Deep folders first, as nothing of them changes those above
            return array_reverse(array_map(static fn(int $hours): int => self::NOW - $hours * self::HOUR, self::FOLDERS));
        }

        protected function environment(): array
        {
            $environment = parent::environment();
            $environment['uniqueIds'] = true;
            $environment['files'] = array_combine(self::files(), self::files());
            $environment['links'] = self::LINKS;
            $environment['folderTimes'] = self::folderTimes();
            return $environment;
        }

        protected function observedTables(): array
        {
            $tables = parent::observedTables();
            foreach (self::ROOTS as $root) {
                $tables['fileTree'][$root] = $this->tree($root);
            }
            return $tables;
        }

        private function tree(string $folder): array
        {
            $paths = [];
            foreach (scandir($this->instancePath . '/' . $folder) as $name) {
                $path = $folder . '/' . $name;
                $full = $this->instancePath . '/' . $path;
                if ($name === '.' || $name === '..') {
                    continue;
                }
                if (is_link($full)) {
                    $paths[] = $path . ' -> ' . readlink($full);
                } elseif (is_dir($full)) {
                    array_push($paths, $path . '/', ...$this->tree($path));
                } else {
                    $paths[] = $path;
                }
            }
            sort($paths);
            return $paths;
        }

        public static function scenarios(): \Generator
        {
            $command = static fn(string ...$arguments): array => ['COMMAND', implode(' ', $arguments), ['tokens' => ['form:cleanup:uploads', ...$arguments], 'at' => self::NOW]];
            yield 'old uploads' => [[
                $command('1:/user_upload/', '--dry-run', '-v'),
                $command('1:/user_upload/', '1:/more/', '--dry-run', '-r', '2'),
                $command('1:/missing/', '9:/user_upload/', 'nothing', '-n'),
                $command('1:/user_upload/', '-r0', '-n'),
                $command('1:/user_upload/', '--retention-period=100000', '-n'),
                $command('1:/user_upload/', '-n', '-v'),
                $command('1:/user_upload/', '-n'),
                $command('-n'),
            ]];
            yield 'old uploads of several folders' => [[
                $command('1:/user_upload', '1:/more/', '--force', '--ansi', '-vv', '-r', '1'),
            ]];
        }
    }
}
