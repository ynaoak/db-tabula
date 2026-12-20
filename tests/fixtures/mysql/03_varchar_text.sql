CREATE TABLE posts (
    id INT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    title VARCHAR(255) NOT NULL,
    body TEXT,
    summary TINYTEXT,
    content MEDIUMTEXT,
    raw LONGTEXT
);
