CREATE TABLE categories (
    id INT IDENTITY(1,1) NOT NULL,
    name NVARCHAR(100) NOT NULL,
    parent_id INT,
    CONSTRAINT pk_categories PRIMARY KEY (id),
    CONSTRAINT fk_cat_parent FOREIGN KEY (parent_id) REFERENCES categories(id)
);

CREATE TABLE articles (
    id INT IDENTITY(1,1) NOT NULL,
    category_id INT NOT NULL,
    title NVARCHAR(255) NOT NULL,
    content NVARCHAR(MAX),
    published BIT NOT NULL DEFAULT 0,
    CONSTRAINT pk_articles PRIMARY KEY (id),
    CONSTRAINT fk_art_cat FOREIGN KEY (category_id) REFERENCES categories(id) ON DELETE CASCADE
);
