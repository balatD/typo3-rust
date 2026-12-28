CREATE TABLE tx_rustoracleformfrontend_event (
	uid int(11) unsigned NOT NULL auto_increment,
	name varchar(255) DEFAULT '' NOT NULL,
	detail text,
	PRIMARY KEY (uid)
);

CREATE TABLE tx_rustoracleformfrontend_submission (
	uid int(11) unsigned NOT NULL auto_increment,
	pid int(11) unsigned DEFAULT 0 NOT NULL,
	tstamp int(11) unsigned DEFAULT 0 NOT NULL,
	crdate int(11) unsigned DEFAULT 0 NOT NULL,
	name varchar(255) DEFAULT '' NOT NULL,
	message text,
	colors varchar(255) DEFAULT '' NOT NULL,
	day bigint(20) DEFAULT 0,
	accepted smallint(5) unsigned DEFAULT 0 NOT NULL,
	amount decimal(10,2) DEFAULT '0.00' NOT NULL,
	nested varchar(255) DEFAULT '' NOT NULL,
	password varchar(255) DEFAULT '' NOT NULL,
	PRIMARY KEY (uid)
);

CREATE TABLE tx_rustoracleformfrontend_plain (
	name varchar(255) DEFAULT '' NOT NULL,
	value varchar(255) DEFAULT '' NOT NULL
);
